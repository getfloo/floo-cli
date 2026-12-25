//! `floo db import`: load a pg_dump file into an environment's database.
//!
//! Runs the local `psql` (plain SQL dumps) or `pg_restore` (custom, tar and
//! directory dumps) against the environment's `DATABASE_URL`, the same way
//! `floo db dump` runs `pg_dump`, so it reaches Neon and floo Postgres alike.
//! The load is one transaction that stops at the first error, so a failed
//! load leaves no rows or tables behind. Postgres never rolls back `setval`
//! or `nextval`, so sequences that already existed can keep a new value.
//! After the load every sequence owned by a column is moved past that
//! column's highest value, so the first insert after an import never collides
//! with an imported row.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{self, Command, Stdio};
use std::thread;

use super::db::{connection, exit_with, read_database_url, PG_DUMP_INSTALL_HINT};
use crate::errors::{ErrorCode, FlooError};
use crate::output;

/// A custom-format archive starts with these bytes.
const ARCHIVE_MAGIC: &[u8] = b"PGDMP";
/// SQLite's 16-byte database header. A file extension alone is ambiguous.
const SQLITE_MAGIC: &[u8] = b"SQLite format 3\0";
/// A tar-format archive is a tar file: its first member, `toc.dat`, holds the
/// archive header, and the tar header carries this magic at byte 257.
const TAR_MAGIC: &[u8] = b"ustar";
const TAR_MAGIC_AT: usize = 257;

/// Moves each sequence owned by a column (`serial` or identity) past the
/// highest value in that column, when the column holds a higher value than
/// the sequence has handed out. A dump made by pg_dump sets its sequences
/// itself; SQL from other tools often does not, and the first insert then
/// fails with a duplicate key. Only sequences the importing role may update,
/// on tables it may read, are touched. Each change is reported as a notice
/// that `sequences_set` reads back; a pg_dump file sets
/// `client_min_messages = warning`, so the step sets it back first.
const SYNC_SEQUENCES_SQL: &str = r"
SET client_min_messages = notice;
DO $floo_import$
DECLARE
  r record;
  top bigint;
  used bigint;
BEGIN
  FOR r IN
    SELECT s.oid::regclass AS seq, t.oid::regclass AS tbl, a.attname AS col
    FROM pg_depend d
    JOIN pg_class s ON s.oid = d.objid AND s.relkind = 'S'
    JOIN pg_sequence q ON q.seqrelid = s.oid AND q.seqincrement > 0
    JOIN pg_class t ON t.oid = d.refobjid
    JOIN pg_namespace n ON n.oid = t.relnamespace
    JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = d.refobjsubid
    WHERE d.classid = 'pg_class'::regclass
      AND d.refclassid = 'pg_class'::regclass
      AND d.deptype IN ('a', 'i')
      AND n.nspname NOT IN ('pg_catalog', 'information_schema')
  LOOP
    -- Asked here, not in the query: the planner may call a filter on rows
    -- the joins would drop, and has_sequence_privilege fails on a table.
    CONTINUE WHEN NOT has_sequence_privilege(r.seq, 'SELECT, UPDATE')
      OR NOT has_table_privilege(r.tbl, 'SELECT');
    EXECUTE format('SELECT max(%I)::bigint FROM %s', r.col, r.tbl) INTO top;
    EXECUTE format('SELECT CASE WHEN is_called THEN last_value ELSE last_value - 1 END FROM %s', r.seq) INTO used;
    IF top IS NOT NULL AND top > used THEN
      PERFORM setval(r.seq, top, true);
      RAISE NOTICE 'floo-sequence-set % %', r.seq, top;
    END IF;
  END LOOP;
END
$floo_import$;
";

const SEQUENCE_NOTICE: &str = "NOTICE:  floo-sequence-set ";

/// How a dump file is loaded.
#[derive(Debug, PartialEq, Eq)]
enum DumpFormat {
    /// Plain SQL, loaded with psql.
    Plain,
    /// A custom, tar or directory archive, loaded with pg_restore.
    Archive,
}

fn dump_format(file: &Path) -> Result<DumpFormat, FlooError> {
    if file.is_dir() {
        return Ok(DumpFormat::Archive);
    }
    let mut head = Vec::with_capacity(TAR_MAGIC_AT + TAR_MAGIC.len());
    std::fs::File::open(file)
        .map_err(|e| read_failed(file, &e))?
        .take((TAR_MAGIC_AT + TAR_MAGIC.len()) as u64)
        .read_to_end(&mut head)
        .map_err(|e| read_failed(file, &e))?;
    if head.starts_with(SQLITE_MAGIC) {
        return Err(FlooError::with_suggestion(
            ErrorCode::Other("DB_IMPORT_SQLITE".to_string()),
            "This file is a SQLite database. Use a PostgreSQL dump.",
            "Migrate the schema and rows to a local Postgres database, verify them, then use pg_dump to export it.",
        ));
    }
    let tar = head.get(TAR_MAGIC_AT..) == Some(TAR_MAGIC);
    Ok(if head.starts_with(ARCHIVE_MAGIC) || tar {
        DumpFormat::Archive
    } else {
        DumpFormat::Plain
    })
}

fn trim_eol(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// True for the owner and grant statements `pg_restore --no-owner
/// --no-privileges` leaves out. pg_dump writes each on one line. The
/// managed role is `app`, so a dump's `OWNER TO postgres` or
/// `GRANT ... TO anon` names a role the database does not have.
fn is_owner_or_grant(line: &[u8]) -> bool {
    line.ends_with(b";")
        && ((line.starts_with(b"ALTER ") && line.windows(10).any(|w| w == b" OWNER TO "))
            || line.starts_with(b"GRANT ")
            || line.starts_with(b"REVOKE ")
            || line.starts_with(b"ALTER DEFAULT PRIVILEGES "))
}

/// Where a line of SQL starts: at the top level or inside something that
/// runs on across lines, where a line that looks like a statement is data.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Lexed {
    /// Top level. `open` is true inside a statement not yet ended by `;`.
    Top { open: bool },
    /// A '...' string; `escapes` for an E'...' string, where `\` escapes.
    Quoted { escapes: bool },
    /// A "..." identifier.
    Ident,
    /// A $tag$...$tag$ string, holding its tag.
    Dollar(Vec<u8>),
    /// A block comment, holding its nesting depth.
    Comment(usize),
    /// `COPY ... FROM stdin` data, up to a `\.` line.
    CopyData,
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The `$tag$` that opens a dollar-quoted string at `line[i]`, if one does.
fn dollar_tag(line: &[u8], i: usize) -> Option<Vec<u8>> {
    if i > 0 && is_ident_byte(line[i - 1]) {
        return None;
    }
    let rest = &line[i + 1..];
    let len = rest.iter().position(|&b| !is_ident_byte(b))?;
    let tag_ok = len == 0 || !rest[0].is_ascii_digit();
    (tag_ok && rest[len] == b'$').then(|| line[i..i + len + 2].to_vec())
}

/// The state after one line, scanning it from `state`. Follows Postgres's
/// lexer only as far as telling data from statements: strings, quoted
/// identifiers, dollar quotes, nested block comments and line comments.
fn lex_line(mut state: Lexed, line: &[u8]) -> Lexed {
    let mut i = 0;
    while i < line.len() {
        let b = line[i];
        let next = line.get(i + 1).copied();
        match &mut state {
            Lexed::Top { open } => match b {
                b'-' if next == Some(b'-') => break,
                b'/' if next == Some(b'*') => {
                    state = Lexed::Comment(1);
                    i += 1;
                }
                b'\'' => {
                    let e = i > 0 && matches!(line[i - 1], b'E' | b'e');
                    let word = i > 1 && is_ident_byte(line[i - 2]);
                    *open = true;
                    state = Lexed::Quoted {
                        escapes: e && !word,
                    };
                }
                b'"' => state = Lexed::Ident,
                b'$' => match dollar_tag(line, i) {
                    Some(tag) => {
                        i += tag.len() - 1;
                        state = Lexed::Dollar(tag);
                    }
                    None => *open = true,
                },
                b';' => *open = false,
                b if b.is_ascii_whitespace() => {}
                _ => *open = true,
            },
            Lexed::Quoted { escapes } => match b {
                b'\\' if *escapes => i += 1,
                b'\'' if next == Some(b'\'') => i += 1,
                b'\'' => state = Lexed::Top { open: true },
                _ => {}
            },
            Lexed::Ident => match b {
                b'"' if next == Some(b'"') => i += 1,
                b'"' => state = Lexed::Top { open: true },
                _ => {}
            },
            Lexed::Dollar(tag) => {
                if line[i..].starts_with(tag) {
                    i += tag.len() - 1;
                    state = Lexed::Top { open: true };
                }
            }
            Lexed::Comment(depth) => {
                if b == b'/' && next == Some(b'*') {
                    *depth += 1;
                    i += 1;
                } else if b == b'*' && next == Some(b'/') {
                    *depth -= 1;
                    i += 1;
                    if *depth == 0 {
                        state = Lexed::Top { open: false };
                    }
                }
            }
            Lexed::CopyData => break,
        }
        i += 1;
    }
    state
}

/// Copy a plain dump to psql with its owner and grant statements blanked,
/// then the sequence step. Only a whole statement on a line that starts at
/// the top level is blanked, never a line inside a string, a function body,
/// a comment or `COPY ... FROM stdin` data. A blanked statement becomes an
/// empty line, so the line numbers in psql's errors are still the file's.
/// Returns how many statements were blanked.
fn copy_plain_dump(src: impl BufRead, mut dst: impl Write) -> io::Result<usize> {
    let mut src = src;
    let mut line = Vec::new();
    let mut state = Lexed::Top { open: false };
    let mut skipped = 0;
    loop {
        line.clear();
        if src.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let body = trim_eol(&line);
        let at_statement_start = state == Lexed::Top { open: false };
        if state == Lexed::CopyData {
            if body == b"\\." {
                state = Lexed::Top { open: false };
            }
        } else if at_statement_start && is_owner_or_grant(body) {
            skipped += 1;
            dst.write_all(b"\n")?;
            continue;
        } else {
            state = lex_line(state, body);
            let copy = body.starts_with(b"COPY ") && body.ends_with(b" FROM stdin;");
            if at_statement_start && copy && state == (Lexed::Top { open: false }) {
                state = Lexed::CopyData;
            }
        }
        dst.write_all(&line)?;
    }
    dst.write_all(b"\n")?;
    dst.write_all(SYNC_SEQUENCES_SQL.as_bytes())?;
    Ok(skipped)
}

/// The sequences the sequence step moved, as `(sequence, value)`.
fn sequences_set(stderr: &str) -> Vec<(String, String)> {
    stderr
        .lines()
        .filter_map(|l| l.split_once(SEQUENCE_NOTICE).map(|(_, rest)| rest))
        .filter_map(|rest| rest.trim().rsplit_once(' '))
        .map(|(seq, value)| (seq.to_string(), value.to_string()))
        .collect()
}

/// The errors in a client's stderr, without the sequence step's notices.
fn error_detail(stderr: &str) -> String {
    stderr
        .lines()
        .filter(|l| !l.contains(SEQUENCE_NOTICE))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Map a failed load to a floo error that says what rolled back and what may
/// not have, with the fix for the failures a migration meets most.
fn import_failure(tool: &str, detail: &str) -> FlooError {
    let message = format!(
        "{tool} stopped at an error, so no rows or tables were imported. Sequences that already existed may have changed, because Postgres does not roll them back: check them before you retry or resume writes. {detail}"
    );
    let suggestion = if detail.contains("invalid command \\restrict")
        || detail.contains("unsupported version")
    {
        Some(format!(
            "Your {tool} is older than the pg_dump that made this file. {PG_DUMP_INSTALL_HINT}"
        ))
    // Asked before "already exists", which a duplicate key's DETAIL also says.
    } else if detail.contains("duplicate key") {
        Some(
            "The tables already hold some of these rows. Import into an empty database, \
             or a dump made with `--clean --if-exists` to replace them."
                .to_string(),
        )
    } else if detail.contains("already exists") {
        Some(
            "The database already has these tables, likely from your app's migrations. \
             Import a data-only dump (`pg_dump --data-only`), or one made with \
             `--clean --if-exists` to replace them."
                .to_string(),
        )
    } else {
        None
    };
    FlooError {
        code: ErrorCode::Other("DB_IMPORT_FAILED".to_string()),
        message,
        suggestion,
    }
}

/// The local tool's version line, or `None` when it is not on PATH.
fn tool_version(tool: &str) -> Option<String> {
    let out = Command::new(tool).arg("--version").output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Run `tool` with `args`, feeding `input` to its stdin from a thread so a
/// client that stops early never blocks on a full pipe. Returns its stderr
/// and what `input` returned, or what the client printed when it failed.
fn run_client(
    tool: &str,
    args: &[String],
    password: &str,
    input: impl FnOnce(process::ChildStdin) -> io::Result<usize> + Send + 'static,
) -> Result<(String, usize), String> {
    let mut child = Command::new(tool)
        .args(args)
        .env("PGPASSWORD", password)
        // Applies only when DATABASE_URL does not set sslmode itself.
        .env("PGSSLMODE", "require")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdin = child.stdin.take().expect("stdin is piped");
    let feeder = thread::spawn(move || input(stdin));
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let fed = feeder.join().expect("the feeder thread does not panic");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if !out.status.success() {
        return Err(error_detail(&stderr));
    }
    // A client that succeeded read all its input, so a failed copy means
    // the file could not be read.
    let fed = fed.map_err(|e| format!("Reading the file failed: {e}"))?;
    Ok((stderr, fed))
}

fn psql_args(url: &str) -> Vec<String> {
    vec![
        format!("--dbname={url}"),
        "--no-psqlrc".to_string(),
        "--no-password".to_string(),
        "--quiet".to_string(),
        "--single-transaction".to_string(),
        "--set=ON_ERROR_STOP=1".to_string(),
        "--file=-".to_string(),
    ]
}

fn pg_restore_args(url: &str, file: &Path) -> Vec<String> {
    vec![
        format!("--dbname={url}"),
        "--no-owner".to_string(),
        "--no-privileges".to_string(),
        "--no-password".to_string(),
        "--single-transaction".to_string(),
        "--exit-on-error".to_string(),
        file.display().to_string(),
    ]
}

/// What one import did.
struct Imported {
    skipped: usize,
    sequences: Vec<(String, String)>,
}

/// Load the dump and move the sequences. A plain dump and the sequence step
/// share one psql transaction; an archive is one pg_restore transaction,
/// then the sequence step in its own.
fn load(format: &DumpFormat, database_url: &str, file: &Path) -> Result<Imported, FlooError> {
    let conn = connection(database_url)?;
    let psql = psql_args(&conn.url);
    if *format == DumpFormat::Plain {
        let reader = std::fs::File::open(file).map_err(|e| read_failed(file, &e))?;
        let (stderr, skipped) = run_client("psql", &psql, &conn.password, move |stdin| {
            copy_plain_dump(BufReader::new(reader), stdin)
        })
        // psql names its input `<stdin>`; the lines are the file's.
        .map_err(|d| import_failure("psql", &d.replace("<stdin>", &file.display().to_string())))?;
        return Ok(Imported {
            skipped,
            sequences: sequences_set(&stderr),
        });
    }
    let restore = pg_restore_args(&conn.url, file);
    run_client("pg_restore", &restore, &conn.password, |_| Ok(0))
        .map_err(|d| import_failure("pg_restore", &d))?;
    let (stderr, _) = run_client("psql", &psql, &conn.password, |mut stdin| {
        stdin.write_all(SYNC_SEQUENCES_SQL.as_bytes()).map(|()| 0)
    })
    .map_err(|d| {
        FlooError::new(
            ErrorCode::Other("DB_IMPORT_SEQUENCES_FAILED".to_string()),
            format!(
                "The dump was imported, but moving its sequences past their columns' highest values failed, so the next insert may get an id that is taken. {d}"
            ),
        )
    })?;
    Ok(Imported {
        skipped: 0,
        sequences: sequences_set(&stderr),
    })
}

fn read_failed(file: &Path, e: &io::Error) -> FlooError {
    FlooError::new(
        ErrorCode::Other("DB_IMPORT_READ_FAILED".to_string()),
        format!("Could not read {}: {e}", file.display()),
    )
}

/// Check the local tools before any credential is read, so a missing client
/// never costs an audited secret read.
fn require_tools(format: &DumpFormat) -> String {
    let tools: &[&str] = match format {
        DumpFormat::Plain => &["psql"],
        DumpFormat::Archive => &["pg_restore", "psql"],
    };
    let mut versions = Vec::new();
    for tool in tools {
        let Some(version) = tool_version(tool) else {
            exit_with(&FlooError::with_suggestion(
                ErrorCode::Other("PSQL_NOT_FOUND".to_string()),
                format!("{tool} was not found on PATH. `floo db import` runs your local {tool}."),
                PG_DUMP_INSTALL_HINT,
            ));
        };
        versions.push(version);
    }
    versions.swap_remove(0)
}

fn confirm(environment: &str, app_name: &str, file: &Path, yes: bool) {
    use crate::confirm::{confirm_tier2, ConfirmOutcome};
    match confirm_tier2(
        "Import",
        &format!(
            "{} into the {environment} database of '{app_name}'",
            file.display()
        ),
        yes,
    ) {
        ConfirmOutcome::Proceed => {}
        ConfirmOutcome::Aborted => {
            if output::is_json_mode() {
                output::success("Cancelled.", Some(serde_json::json!({"cancelled": true})));
            } else {
                output::info("Cancelled.", None);
            }
            process::exit(0);
        }
        ConfirmOutcome::Refused { suggestion } => crate::confirm::exit_refused(
            &format!(
                "Refusing to import into the {environment} database of '{app_name}' without confirmation."
            ),
            &suggestion,
        ),
    }
}

pub fn import(app_flag: Option<&str>, environment: &str, file: &Path, yes: bool) {
    use crate::confirm::{RiskMetadata, Tier};

    let format = dump_format(file).unwrap_or_else(|e| exit_with(&e));
    let format_name = match format {
        DumpFormat::Plain => "plain",
        DumpFormat::Archive => "archive",
    };
    if output::is_dry_run_mode() {
        let risk: RiskMetadata = Tier::Two.into();
        output::dry_run_preview(
            &format!(
                "Would import {} ({format_name}) into the {environment} database in one transaction, then move each sequence past its column's highest value.",
                file.display()
            ),
            serde_json::json!({
                "action": "db_import",
                "app": app_flag,
                "env": environment,
                "file": file.display().to_string(),
                "format": format_name,
                "destructive": risk.destructive,
                "data_loss": risk.data_loss,
                "tier": risk.tier,
            }),
        );
        return;
    }

    let version = require_tools(&format);
    super::require_auth();
    let client = super::init_client(None);
    let (app_id, app_name) = super::resolve_app_from_config(&client, app_flag);
    confirm(environment, &app_name, file, yes);
    let database_url = read_database_url(&client, &app_id, &app_name, environment, "import into");

    if !output::is_json_mode() {
        output::info(
            &format!(
                "Importing {} into the {environment} database of '{app_name}' with {version}...",
                file.display()
            ),
            None,
        );
    }
    let imported = load(&format, &database_url, file).unwrap_or_else(|e| exit_with(&e));

    let mut message = format!(
        "Imported {} into the {environment} database of '{app_name}'.",
        file.display()
    );
    if imported.skipped > 0 {
        message.push_str(&format!(
            " Skipped {} owner and grant statements, as pg_restore --no-owner --no-privileges does.",
            imported.skipped
        ));
    }
    if !imported.sequences.is_empty() {
        message.push_str(&format!(
            " Moved {} sequences past their columns' highest values.",
            imported.sequences.len()
        ));
    }
    let sequences: Vec<_> = imported
        .sequences
        .iter()
        .map(|(seq, value)| serde_json::json!({"sequence": seq, "value": value}))
        .collect();
    output::success(
        &message,
        Some(serde_json::json!({
            "app": app_name,
            "env": environment,
            "file": file.display().to_string(),
            "format": format_name,
            "skipped_owner_and_grant_statements": imported.skipped,
            "sequences_set": sequences,
        })),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filtered(dump: &str) -> (String, usize) {
        let mut out = Vec::new();
        let skipped = copy_plain_dump(dump.as_bytes(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let body = text.strip_suffix(SYNC_SEQUENCES_SQL).unwrap().to_string();
        (body, skipped)
    }

    #[test]
    fn test_plain_dump_blanks_owners_and_grants_keeping_line_numbers() {
        let dump = "CREATE TABLE public.t (id integer);\n\
                    ALTER TABLE public.t OWNER TO postgres;\n\
                    GRANT ALL ON TABLE public.t TO anon;\n\
                    REVOKE ALL ON SCHEMA public FROM PUBLIC;\n\
                    ALTER DEFAULT PRIVILEGES FOR ROLE postgres GRANT ALL ON TABLES TO anon;\n\
                    SELECT pg_catalog.setval('public.t_id_seq', 3, true);\n";
        let (body, skipped) = filtered(dump);
        assert_eq!(skipped, 4);
        assert_eq!(
            body,
            "CREATE TABLE public.t (id integer);\n\n\n\n\nSELECT pg_catalog.setval('public.t_id_seq', 3, true);\n\n"
        );
    }

    #[test]
    fn test_plain_dump_keeps_copy_data_that_looks_like_a_grant() {
        let dump = "COPY public.notes (body) FROM stdin;\n\
                    GRANT ALL ON TABLE x TO y;\n\
                    \\.\n\
                    GRANT ALL ON TABLE x TO y;\n";
        let (body, skipped) = filtered(dump);
        assert_eq!(skipped, 1);
        assert_eq!(
            body,
            "COPY public.notes (body) FROM stdin;\nGRANT ALL ON TABLE x TO y;\n\\.\n\n\n"
        );
    }

    #[test]
    fn test_plain_dump_keeps_grant_lines_inside_strings_bodies_and_comments() {
        let dump = "INSERT INTO notes VALUES ('first line\n\
                    GRANT ALL ON TABLE x TO y;\n\
                    last');\n\
                    CREATE FUNCTION f() RETURNS void AS $body$\n\
                    GRANT ALL ON TABLE x TO y;\n\
                    $body$ LANGUAGE sql;\n\
                    INSERT INTO notes VALUES (E'it\\'s\n\
                    GRANT ALL ON TABLE x TO y;\n\
                    ');\n\
                    /* a /* nested */\n\
                    GRANT ALL ON TABLE x TO y;\n\
                    */\n\
                    SELECT 1, \"odd'name\";\n\
                    GRANT ALL ON TABLE x TO y;\n";
        let (body, skipped) = filtered(dump);
        assert_eq!(skipped, 1, "{body}");
        assert_eq!(
            body.matches("GRANT ALL ON TABLE x TO y;").count(),
            4,
            "{body}"
        );
        assert!(body.ends_with("SELECT 1, \"odd'name\";\n\n\n"), "{body}");
    }

    #[test]
    fn test_sqlite_header_rejected_even_when_renamed_to_sql() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("renamed.sql");
        std::fs::write(&path, b"SQLite format 3\0payload").unwrap();
        let err = dump_format(&path).unwrap_err();
        assert!(err.message.contains("SQLite database"));
        let plain = dir.path().join("renamed.sqlite");
        std::fs::write(&plain, b"SELECT 'SQLite format 3';").unwrap();
        assert_eq!(dump_format(&plain).unwrap(), DumpFormat::Plain);
    }

    #[test]
    fn test_dump_format_reads_the_archive_magic() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("a.sql");
        let archive = dir.path().join("a.dump");
        std::fs::write(&plain, "-- PostgreSQL database dump\n").unwrap();
        std::fs::write(&archive, b"PGDMP\x01\x10").unwrap();
        assert_eq!(dump_format(&plain).unwrap(), DumpFormat::Plain);
        assert_eq!(dump_format(&archive).unwrap(), DumpFormat::Archive);
        assert_eq!(dump_format(dir.path()).unwrap(), DumpFormat::Archive);
        let mut tar = b"toc.dat".to_vec();
        tar.resize(TAR_MAGIC_AT, 0);
        tar.extend_from_slice(b"ustar\x0000");
        let tar_file = dir.path().join("a.tar");
        std::fs::write(&tar_file, tar).unwrap();
        assert_eq!(dump_format(&tar_file).unwrap(), DumpFormat::Archive);
    }

    #[test]
    fn test_sequences_set_reads_the_notices() {
        let stderr = "psql:<stdin>:40: NOTICE:  floo-sequence-set public.users_id_seq 42\n\
                      psql:<stdin>:40: NOTICE:  floo-sequence-set \"Odd\".\"T_id_seq\" 7\n";
        assert_eq!(
            sequences_set(stderr),
            vec![
                ("public.users_id_seq".to_string(), "42".to_string()),
                ("\"Odd\".\"T_id_seq\"".to_string(), "7".to_string()),
            ]
        );
    }

    #[test]
    fn test_import_failure_names_the_fix_for_existing_tables() {
        let e = import_failure(
            "psql",
            "psql:app.sql:12: ERROR:  relation \"users\" already exists",
        );
        assert!(e.message.contains("no rows or tables were imported"));
        assert!(e.message.contains("Sequences that already existed"));
        assert!(e.suggestion.unwrap().contains("--data-only"));
    }

    #[test]
    fn test_import_failure_names_the_fix_for_duplicate_rows() {
        output::set_json_mode(false);
        output::set_dry_run_mode(false);
        let e = import_failure(
            "psql",
            "psql:app.sql:3: ERROR:  duplicate key value violates unique constraint \"users_pkey\"\nDETAIL:  Key (id)=(1) already exists.",
        );
        assert!(e.suggestion.unwrap().contains("some of these rows"));
    }

    #[test]
    fn test_import_failure_flags_an_old_psql() {
        let e = import_failure("psql", "psql:app.sql:1: invalid command \\restrict");
        assert!(e.suggestion.unwrap().contains("PostgreSQL 19+"));
    }
}
