use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use reqwest::blocking::Client;
use reqwest::header::USER_AGENT;
use reqwest::StatusCode;
use ring::signature;
use sha2::{Digest, Sha256};

use crate::errors::{ErrorCode, FlooError};

pub(crate) mod http;

// Release pages on github.com, not api.github.com: the API allows 60 anonymous
// requests an hour per IP, and a shared network exhausts that (Dec 17, 2026).
const DEFAULT_RELEASES_BASE: &str = "https://github.com/getfloo/floo-cli/releases";
const RELEASES_PAGE: &str = "https://github.com/getfloo/floo-cli/releases";
// ring verifies RSA signatures against PKCS#1 DER, so keep this as
// "RSA PUBLIC KEY" rather than SubjectPublicKeyInfo "PUBLIC KEY" PEM.
const DEFAULT_RELEASE_PUBLIC_KEY_PEM: &str = r#"-----BEGIN RSA PUBLIC KEY-----
MIIBigKCAYEAoxTcA648/UUTEcmZbiZbwGsQJIjI/CwEda/3Zwky26hOdu3ccQKD
U3lXj7c/cAvr0Y+ISnf23YvBr68q0kI0IhihYE74MoOKe0QjRv7aK0cYgIWKj5SZ
xcw0CLvMm36rNG7iZBHJb3Jbew5ebMpaRyCZBnruHQocHQammzUkuDjeJ753ZFmu
Y8Fyr/CLO+F2V7Bou/qh4DA0tJ8Ams4HLTUGAfXHgj3Q5L9DIZC6iDzGqg70DblC
wNrr/n+zx6TCjonKraYxDUXruR6Za6XrKSbTrq6Bh1DFYK5DM3m9OIdiMx2EC+yD
3iY/CZRC/auqq4CQeXLQyxTsExxnvG3O4Ci77MTZH4NSnngkkw5KrcvqCC9KVI9J
IViei4zB3GoTGDm9+FC02cCozhKiTvAqzdb+ieszMNsavQNdOy1qO9bQfObWWvay
Z4rrRM3hE+rKyk5WHrPZcR77YiqZ6cwXVl7g8gJ0JIQi2a8oHzmjQc7n+j1Nmglh
Wk6BmNyJThezAgMBAAE=
-----END RSA PUBLIC KEY-----"#;

/// One platform's binary in one tagged release; its `.sha256` and `.sig` sit beside it.
#[derive(Debug, Clone)]
pub(crate) struct ReleaseAsset {
    pub(crate) version: String,
    pub(crate) asset_name: String,
    releases_base: String,
}

#[derive(Debug, Clone)]
pub struct UpdateResult {
    pub version: String,
    pub install_path: PathBuf,
}

pub(crate) fn releases_base() -> String {
    env::var("FLOO_UPDATE_RELEASES_BASE").unwrap_or_else(|_| DEFAULT_RELEASES_BASE.to_string())
}

pub(crate) fn target_asset_name() -> Result<String, FlooError> {
    let os = env::consts::OS;
    let arch = env::consts::ARCH;

    let target = match (os, arch) {
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("linux", "x86_64") => "x86_64-unknown-linux-musl",
        ("linux", "aarch64") => "aarch64-unknown-linux-musl",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc.exe",
        _ => {
            return Err(FlooError::with_suggestion(
                ErrorCode::UnsupportedPlatform,
                format!("Platform '{os}/{arch}' is not supported for automatic updates."),
                "Download a release binary manually from https://github.com/getfloo/floo-cli/releases",
            ));
        }
    };

    Ok(format!("floo-{target}"))
}

/// GitHub answers 403 or 429 when it rate-limits a network, so say that rather
/// than suggest the tag is wrong.
fn github_status_error(code: ErrorCode, what: &str, status: StatusCode) -> FlooError {
    if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
        return FlooError::with_suggestion(
            code,
            format!("GitHub refused the {what} with status {status}, which it returns while it rate-limits your network."),
            "Wait a few minutes, then try again.",
        );
    }
    FlooError::with_suggestion(
        code,
        format!("The {what} failed with status {status}."),
        format!("Check {RELEASES_PAGE}, then try again."),
    )
}

/// The release to install: `version` as given, or the tag GitHub's
/// `/releases/latest` page redirects to.
pub(crate) fn resolve_release(
    client: &Client,
    releases_base: &str,
    version: Option<&str>,
) -> Result<ReleaseAsset, FlooError> {
    let asset_name = target_asset_name()?;
    let releases_base = releases_base.trim_end_matches('/').to_string();
    let version = match version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(tag) => tag.to_string(),
        None => latest_tag(client, &releases_base)?,
    };
    Ok(ReleaseAsset {
        version,
        asset_name,
        releases_base,
    })
}

fn latest_tag(client: &Client, releases_base: &str) -> Result<String, FlooError> {
    let response = client
        .head(format!("{releases_base}/latest"))
        .header(USER_AGENT, "floo-cli-updater")
        .send()
        .map_err(|e| {
            FlooError::with_suggestion(
                ErrorCode::ReleaseLookupFailed,
                format!(
                    "Failed to look up the latest release: {}",
                    http::error_chain(e)
                ),
                http::CONNECTION_HINT,
            )
        })?;
    if !response.status().is_success() {
        return Err(github_status_error(
            ErrorCode::ReleaseLookupFailed,
            "latest release lookup",
            response.status(),
        ));
    }
    // Redirects were followed: the final page is `<releases>/tag/<tag>`.
    response
        .url()
        .path()
        .rsplit_once("/tag/")
        .map(|(_, tag)| tag)
        .filter(|tag| !tag.is_empty() && !tag.contains('/'))
        .map(ToString::to_string)
        .ok_or_else(|| {
            FlooError::with_suggestion(
                ErrorCode::ReleaseParseError,
                "GitHub did not redirect the latest release to a version tag.".to_string(),
                format!("Check {RELEASES_PAGE} for a published release."),
            )
        })
}

/// Download one file of `release`. A 404 means the release has no such file:
/// a wrong tag, or a release still uploading its artifacts.
fn download_release_file(
    client: &Client,
    release: &ReleaseAsset,
    suffix: &str,
    missing: ErrorCode,
    kind: &str,
) -> Result<Vec<u8>, FlooError> {
    let ReleaseAsset {
        version,
        asset_name,
        releases_base,
    } = release;
    let response = client
        .get(format!(
            "{releases_base}/download/{version}/{asset_name}{suffix}"
        ))
        .header(USER_AGENT, "floo-cli-updater")
        .send()
        .map_err(|e| {
            FlooError::with_suggestion(
                ErrorCode::DownloadFailed,
                format!("Failed to download update asset: {}", http::error_chain(e)),
                http::CONNECTION_HINT,
            )
        })?;

    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Err(FlooError::with_suggestion(
            missing,
            format!("No {kind} asset found for '{asset_name}' in release {version}."),
            format!("Check that {version} exists at {RELEASES_PAGE}. A release that just published may still be uploading; try again in a few minutes."),
        ));
    }
    if !status.is_success() {
        return Err(github_status_error(
            ErrorCode::DownloadFailed,
            "asset download",
            status,
        ));
    }

    response.bytes().map(|bytes| bytes.to_vec()).map_err(|e| {
        FlooError::with_suggestion(
            ErrorCode::DownloadFailed,
            format!("Failed to read downloaded bytes: {}", http::error_chain(e)),
            "Try again.",
        )
    })
}

/// The release binary, only once its SHA256 and RSA signature both check out.
pub(crate) fn download_verified(
    client: &Client,
    release: &ReleaseAsset,
) -> Result<Vec<u8>, FlooError> {
    let binary_bytes = download_release_file(
        client,
        release,
        "",
        ErrorCode::ReleaseAssetMissing,
        "binary",
    )?;
    let checksum_bytes = download_release_file(
        client,
        release,
        ".sha256",
        ErrorCode::ChecksumMissing,
        "checksum",
    )?;
    let expected_checksum = parse_checksum(&String::from_utf8_lossy(&checksum_bytes))?;
    let actual_checksum = sha256_hex(&binary_bytes);

    if actual_checksum != expected_checksum {
        return Err(FlooError::with_suggestion(
            ErrorCode::ChecksumMismatch,
            format!(
                "Checksum mismatch for '{}': expected {}, got {}.",
                release.asset_name, expected_checksum, actual_checksum
            ),
            "Do not run this binary. Retry update later or reinstall via curl -fsSL https://getfloo.com/install.sh | bash",
        ));
    }

    let signature_bytes = download_release_file(
        client,
        release,
        ".sig",
        ErrorCode::ReleaseSignatureMissing,
        "signature",
    )?;
    verify_release_signature(&release.asset_name, &binary_bytes, &signature_bytes)?;
    Ok(binary_bytes)
}

pub(crate) fn parse_checksum(checksum_contents: &str) -> Result<String, FlooError> {
    for line in checksum_contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(token) = trimmed.split_whitespace().next() {
            let normalized = token.to_ascii_lowercase();
            if normalized.len() == 64 && normalized.chars().all(|c| c.is_ascii_hexdigit()) {
                return Ok(normalized);
            }
        }
    }

    Err(FlooError::with_suggestion(
        ErrorCode::ChecksumParseError,
        "Checksum file did not contain a valid SHA256 hash.".to_string(),
        "Try again. If this persists, reinstall via curl -fsSL https://getfloo.com/install.sh | bash",
    ))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn decode_public_key_pem(pem: &str) -> Result<Vec<u8>, FlooError> {
    let body = pem
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("-----"))
        .collect::<String>();

    if body.is_empty() {
        return Err(FlooError::with_suggestion(
            ErrorCode::ReleaseSignatureInvalid,
            "Release verification public key is empty.".to_string(),
            "Reinstall via curl -fsSL https://getfloo.com/install.sh | bash. If this persists, contact support.",
        ));
    }

    BASE64_STANDARD.decode(body).map_err(|e| {
        FlooError::with_suggestion(
            ErrorCode::ReleaseSignatureInvalid,
            format!("Release verification public key is invalid: {e}"),
            "Reinstall via curl -fsSL https://getfloo.com/install.sh | bash. If this persists, contact support.",
        )
    })
}

pub(crate) fn verify_release_signature(
    asset_name: &str,
    binary_bytes: &[u8],
    signature_bytes: &[u8],
) -> Result<(), FlooError> {
    let public_key_der = decode_public_key_pem(DEFAULT_RELEASE_PUBLIC_KEY_PEM)?;
    let public_key =
        signature::UnparsedPublicKey::new(&signature::RSA_PKCS1_2048_8192_SHA256, public_key_der);

    public_key
        .verify(binary_bytes, signature_bytes)
        .map_err(|_| {
            FlooError::with_suggestion(
                ErrorCode::ReleaseSignatureInvalid,
                format!("Signature verification failed for '{asset_name}'."),
                "Do not run this binary. Retry update later or reinstall via curl -fsSL https://getfloo.com/install.sh | bash",
            )
        })
}

fn install_io_error(error: std::io::Error, path: &Path, context: &str) -> FlooError {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        FlooError::with_suggestion(
            ErrorCode::UpdatePermissionDenied,
            format!("Permission denied while writing to '{}'.", path.display()),
            "Re-run with appropriate permissions, or reinstall via curl -fsSL https://getfloo.com/install.sh | bash",
        )
    } else {
        FlooError::new(
            ErrorCode::UpdateInstallFailed,
            format!("{context}: {error}"),
        )
    }
}

#[cfg(unix)]
pub(crate) fn set_executable(path: &Path) -> Result<(), FlooError> {
    use std::os::unix::fs::PermissionsExt;

    let mut permissions = fs::metadata(path)
        .map_err(|e| install_io_error(e, path, "Failed to stat file"))?
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions)
        .map_err(|e| install_io_error(e, path, "Failed to set executable permissions"))
}

#[cfg(not(unix))]
pub(crate) fn set_executable(_path: &Path) -> Result<(), FlooError> {
    Ok(())
}

fn install_path_override() -> Option<PathBuf> {
    env::var("FLOO_UPDATE_TARGET_PATH").ok().map(PathBuf::from)
}

pub(crate) fn resolve_install_path() -> Result<PathBuf, FlooError> {
    if let Some(path) = install_path_override() {
        return Ok(path);
    }

    env::current_exe().map_err(|e| {
        FlooError::with_suggestion(
            ErrorCode::UpdateInstallPathUnresolved,
            format!("Failed to determine installed CLI path: {e}"),
            "Set FLOO_UPDATE_TARGET_PATH to the floo binary path or reinstall via curl -fsSL https://getfloo.com/install.sh | bash",
        )
    })
}

pub(crate) fn install_binary(binary_bytes: &[u8], destination: &Path) -> Result<(), FlooError> {
    let destination_dir = destination.parent().ok_or_else(|| {
        FlooError::new(
            ErrorCode::UpdateInstallFailed,
            "Failed to determine destination directory.".to_string(),
        )
    })?;

    fs::create_dir_all(destination_dir)
        .map_err(|e| install_io_error(e, destination, "Failed to prepare destination directory"))?;

    let temp_name = format!(
        ".{}.tmp-update-{}",
        destination
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("floo"),
        std::process::id()
    );
    let temp_path = destination_dir.join(temp_name);

    let result = (|| {
        fs::write(&temp_path, binary_bytes)
            .map_err(|e| install_io_error(e, destination, "Failed to write update file"))?;
        set_executable(&temp_path)?;
        fs::rename(&temp_path, destination)
            .map_err(|e| install_io_error(e, destination, "Failed to replace existing binary"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

fn run_update_with(
    client: &Client,
    version: Option<&str>,
    releases_base: &str,
    install_path: &Path,
) -> Result<UpdateResult, FlooError> {
    let release = resolve_release(client, releases_base, version)?;

    // Skip download if already on this version (unless a specific version was requested)
    let current = crate::constants::VERSION;
    let remote = release
        .version
        .strip_prefix('v')
        .unwrap_or(&release.version);
    if version.is_none() && remote == current {
        return Err(FlooError::new(
            ErrorCode::AlreadyUpToDate,
            format!("floo {current} is already the latest version."),
        ));
    }

    let binary_bytes = download_verified(client, &release)?;
    install_binary(&binary_bytes, install_path)?;

    Ok(UpdateResult {
        version: release.version,
        install_path: install_path.to_path_buf(),
    })
}

pub fn run_update(version: Option<&str>) -> Result<UpdateResult, FlooError> {
    let client = http::build_client(10, 30)?;
    let install_path = resolve_install_path()?;

    run_update_with(&client, version, &releases_base(), &install_path)
}

pub struct UpdatePlan {
    pub current_version: String,
    pub target_version: String,
    pub install_path: PathBuf,
    pub already_up_to_date: bool,
}

/// Dry-run equivalent of `run_update`: resolves which release WOULD be installed
/// without downloading the binary, verifying its checksum, or touching disk.
/// Reports the release the updater would have targeted so `--dry-run` callers
/// can see the plan without mutating the binary. See feedback 7b98b798.
pub fn check_update(version: Option<&str>) -> Result<UpdatePlan, FlooError> {
    let client = http::build_client(10, 30)?;
    let install_path = resolve_install_path()?;
    let release = resolve_release(&client, &releases_base(), version)?;

    let current = crate::constants::VERSION.to_string();
    let remote = release
        .version
        .strip_prefix('v')
        .unwrap_or(&release.version)
        .to_string();
    let already_up_to_date = version.is_none() && remote == current;

    Ok(UpdatePlan {
        current_version: current,
        target_version: release.version,
        install_path,
        already_up_to_date,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mockito::{Matcher, Server};
    use std::sync::{Mutex, OnceLock};

    #[test]
    fn permission_errors_keep_diagnostics_and_other_errors_remain_failures() {
        let _guard = crate::output::GLOBAL_MODE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        for context in [
            "Failed to prepare destination directory",
            "Failed to write update file",
            "Failed to stat file",
            "Failed to set executable permissions",
            "Failed to replace existing binary",
        ] {
            // Inject ErrorKind directly: independent of uid, ACLs, and platform.
            let denied = install_io_error(
                std::io::Error::from(std::io::ErrorKind::PermissionDenied),
                Path::new("/install/floo"),
                context,
            );
            assert_eq!(denied.code, ErrorCode::UpdatePermissionDenied);
            assert!(denied.message.contains("/install/floo"));
            assert!(denied.suggestion.is_some());
            let other = install_io_error(
                std::io::Error::from(std::io::ErrorKind::NotFound),
                Path::new("/install/floo"),
                context,
            );
            assert_eq!(other.code, ErrorCode::UpdateInstallFailed);
            assert!(other.message.starts_with(context));
        }
    }

    static ENV_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();
    pub(super) const FAKE_BINARY_SIGNATURE_B64: &str = "asvfjb0bQYA5IrimKSPkA+BgWNHyuP3ax4H4qDQPM3jbsHL1C1fQvjmeKbgadkR3t1QxdDF+62s4pJ81LlDFzW6Iz/BXY9nUUabDSVRLVDqN9F21RWxIor/m89snTJSnanhvbh1+nJ3SeYDJSmKVBqRlNld1ACykNVBlU6eXOcD+hc2faJD4m3VSdaQvRUZsXCGTL5YzyyHV86PbUk4tYt9LQsGsa/CAA0h5TX2UMNmkk12byCh7IbV9tt58lXr3+e26+54UhjDSPX29jLcHEATDPgpnllXDGUyZLtJO1GsT7ojyWrlj18M1zvNg7el9l794HSaK8uTFq2bhvURRsGKjOe3NH13+fZYvL/azLrnvT8/zOrAbpToHVcJeuNo4DUHRJMc/U6ulykHYpeF4ebafr6JREmzOQ9VVUP8vBSco7Ocw7fCxyc77dfmZnTMGooIoifKKUhIjk9ZFIUykXU9BRRuZWVap8vNy6NHZw+EM3wxk4o+vA4/wAgAvliU5";

    fn fake_binary_signature() -> Vec<u8> {
        BASE64_STANDARD
            .decode(FAKE_BINARY_SIGNATURE_B64)
            .expect("test signature decodes")
    }

    /// GitHub's `/releases/latest` redirect to the tag page, as HEAD requests.
    fn mock_latest(server: &mut Server, tag: &str) -> [mockito::Mock; 2] {
        [
            server
                .mock("HEAD", "/releases/latest")
                .match_header("user-agent", "floo-cli-updater")
                .with_status(302)
                .with_header("location", &format!("/releases/tag/{tag}"))
                .create(),
            server
                .mock("HEAD", format!("/releases/tag/{tag}").as_str())
                .with_status(200)
                .create(),
        ]
    }

    fn mock_file(server: &mut Server, tag: &str, file: &str, body: &[u8]) -> mockito::Mock {
        server
            .mock("GET", format!("/releases/download/{tag}/{file}").as_str())
            .match_header("user-agent", "floo-cli-updater")
            .with_status(200)
            .with_body(body)
            .create()
    }

    fn update_against(
        server: &Server,
        version: Option<&str>,
    ) -> (Result<UpdateResult, FlooError>, PathBuf, tempfile::TempDir) {
        let client = http::build_client(10, 30).unwrap();
        let temp_dir = tempfile::tempdir().unwrap();
        let install_path = temp_dir.path().join("floo");
        let result = run_update_with(
            &client,
            version,
            &format!("{}/releases", server.url()),
            &install_path,
        );
        (result, install_path, temp_dir)
    }

    #[test]
    fn test_parse_checksum_ok() {
        let value = parse_checksum(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  floo-x86_64-unknown-linux-musl",
        )
        .unwrap();
        assert_eq!(value.len(), 64);
    }

    #[test]
    fn test_parse_checksum_invalid() {
        let result = parse_checksum("not-a-checksum");
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().code, ErrorCode::ChecksumParseError);
    }

    #[test]
    fn test_run_update_with_mock_server_success() {
        let _guard = crate::output::GLOBAL_MODE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let asset_name = target_asset_name().unwrap();
        let binary_bytes = b"fake-binary-content";
        let checksum = sha256_hex(binary_bytes);

        let mut server = Server::new();
        let _latest = mock_latest(&mut server, "v0.2.0");
        let _files = [
            mock_file(&mut server, "v0.2.0", &asset_name, binary_bytes),
            mock_file(
                &mut server,
                "v0.2.0",
                &format!("{asset_name}.sha256"),
                format!("{checksum}  {asset_name}").as_bytes(),
            ),
            mock_file(
                &mut server,
                "v0.2.0",
                &format!("{asset_name}.sig"),
                &fake_binary_signature(),
            ),
        ];

        let (result, install_path, _dir) = update_against(&server, None);
        let result = result.unwrap();

        assert_eq!(result.version, "v0.2.0");
        assert_eq!(result.install_path, install_path);
        assert_eq!(fs::read(install_path).unwrap(), binary_bytes.as_slice());
    }

    #[test]
    fn test_explicit_version_downloads_its_tag_without_a_lookup() {
        let _guard = crate::output::GLOBAL_MODE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let asset_name = target_asset_name().unwrap();
        let mut server = Server::new();
        let latest = server.mock("HEAD", Matcher::Any).expect(0).create();
        let binary = server
            .mock(
                "GET",
                format!("/releases/download/v9.9.9/{asset_name}").as_str(),
            )
            .with_status(404)
            .create();

        let (result, install_path, _dir) = update_against(&server, Some("v9.9.9"));

        let error = result.err().unwrap();
        assert_eq!(error.code, ErrorCode::ReleaseAssetMissing);
        assert!(error.message.contains("v9.9.9"), "{}", error.message);
        assert!(!install_path.exists());
        latest.assert();
        binary.assert();
    }

    #[test]
    fn test_run_update_with_signature_mismatch() {
        let _guard = crate::output::GLOBAL_MODE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let asset_name = target_asset_name().unwrap();
        let binary_bytes = b"fake-binary-content";
        let checksum = sha256_hex(binary_bytes);

        let mut server = Server::new();
        let _latest = mock_latest(&mut server, "v0.2.0");
        let _files = [
            mock_file(&mut server, "v0.2.0", &asset_name, binary_bytes),
            mock_file(
                &mut server,
                "v0.2.0",
                &format!("{asset_name}.sha256"),
                format!("{checksum}  {asset_name}").as_bytes(),
            ),
            mock_file(
                &mut server,
                "v0.2.0",
                &format!("{asset_name}.sig"),
                b"not-a-valid-signature",
            ),
        ];

        let (result, install_path, _dir) = update_against(&server, None);

        assert_eq!(
            result.err().unwrap().code,
            ErrorCode::ReleaseSignatureInvalid
        );
        assert!(!install_path.exists());
    }

    #[test]
    fn test_release_requires_signature() {
        let _guard = crate::output::GLOBAL_MODE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let asset_name = target_asset_name().unwrap();
        let binary_bytes = b"fake-binary-content";
        let checksum = sha256_hex(binary_bytes);

        let mut server = Server::new();
        let _latest = mock_latest(&mut server, "v0.2.0");
        let _files = [
            mock_file(&mut server, "v0.2.0", &asset_name, binary_bytes),
            mock_file(
                &mut server,
                "v0.2.0",
                &format!("{asset_name}.sha256"),
                format!("{checksum}  {asset_name}").as_bytes(),
            ),
        ];
        let _no_signature = server
            .mock(
                "GET",
                format!("/releases/download/v0.2.0/{asset_name}.sig").as_str(),
            )
            .with_status(404)
            .create();

        let (result, install_path, _dir) = update_against(&server, None);

        assert_eq!(
            result.err().unwrap().code,
            ErrorCode::ReleaseSignatureMissing
        );
        assert!(!install_path.exists());
    }

    #[test]
    fn test_run_update_with_checksum_mismatch() {
        let _guard = crate::output::GLOBAL_MODE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        let asset_name = target_asset_name().unwrap();
        let wrong_checksum = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

        let mut server = Server::new();
        let _latest = mock_latest(&mut server, "v0.2.0");
        let _files = [
            mock_file(&mut server, "v0.2.0", &asset_name, b"fake-binary-content"),
            mock_file(
                &mut server,
                "v0.2.0",
                &format!("{asset_name}.sha256"),
                format!("{wrong_checksum}  {asset_name}").as_bytes(),
            ),
        ];

        let (result, install_path, _dir) = update_against(&server, None);

        assert_eq!(result.err().unwrap().code, ErrorCode::ChecksumMismatch);
        assert!(!install_path.exists());
    }

    #[test]
    fn test_rate_limited_lookup_says_so() {
        let _guard = crate::output::GLOBAL_MODE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        for status in [403, 429] {
            let mut server = Server::new();
            let _latest = server
                .mock("HEAD", "/releases/latest")
                .with_status(status)
                .create();

            let (result, _, _dir) = update_against(&server, None);

            let error = result.err().unwrap();
            assert_eq!(error.code, ErrorCode::ReleaseLookupFailed);
            assert!(error.message.contains("rate-limits"), "{}", error.message);
            assert_eq!(
                error.suggestion.as_deref(),
                Some("Wait a few minutes, then try again.")
            );
        }
    }

    #[test]
    fn test_latest_without_a_tag_redirect_is_a_parse_error() {
        let _guard = crate::output::GLOBAL_MODE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::output::set_json_mode(false);
        crate::output::set_dry_run_mode(false);
        // With no published release, /releases/latest lands on /releases.
        let mut server = Server::new();
        let _latest = server
            .mock("HEAD", "/releases/latest")
            .with_status(302)
            .with_header("location", "/releases")
            .create();
        let _list = server.mock("HEAD", "/releases").with_status(200).create();

        let (result, _, _dir) = update_against(&server, None);

        assert_eq!(result.err().unwrap().code, ErrorCode::ReleaseParseError);
    }

    #[test]
    fn test_resolve_install_path_override() {
        let _guard = ENV_MUTEX.get_or_init(|| Mutex::new(())).lock().unwrap();
        let old_value = env::var("FLOO_UPDATE_TARGET_PATH").ok();
        env::set_var("FLOO_UPDATE_TARGET_PATH", "/tmp/floo-test-path");

        let resolved = resolve_install_path().unwrap();
        assert_eq!(resolved, PathBuf::from("/tmp/floo-test-path"));

        if let Some(value) = old_value {
            env::set_var("FLOO_UPDATE_TARGET_PATH", value);
        } else {
            env::remove_var("FLOO_UPDATE_TARGET_PATH");
        }
    }

    #[test]
    fn test_resolve_install_path_uses_current_exe_path() {
        let _guard = ENV_MUTEX.get_or_init(|| Mutex::new(())).lock().unwrap();
        let old_value = env::var("FLOO_UPDATE_TARGET_PATH").ok();
        env::remove_var("FLOO_UPDATE_TARGET_PATH");

        let resolved = resolve_install_path().unwrap();
        assert!(resolved.is_absolute());

        if let Some(value) = old_value {
            env::set_var("FLOO_UPDATE_TARGET_PATH", value);
        }
    }
}
