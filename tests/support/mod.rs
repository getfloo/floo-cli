#[cfg(unix)]
pub fn stdout_terminal() -> (std::fs::File, std::fs::File) {
    use std::os::fd::FromRawFd;
    let mut master = -1;
    let mut slave = -1;
    // SAFETY: openpty receives valid output pointers and null optional settings.
    // On success each fresh descriptor is transferred to exactly one File.
    unsafe {
        assert_eq!(
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut()
            ),
            0
        );
        (
            std::fs::File::from_raw_fd(master),
            std::fs::File::from_raw_fd(slave),
        )
    }
}

/// github.com's `/releases/latest` redirect to `tag`'s page, as the updater's HEAD
/// requests see it. The first mock is the lookup, expected `lookups` times.
#[allow(dead_code)] // init_tests never updates.
pub fn mock_latest_release(
    server: &mut mockito::Server,
    releases_path: &str,
    tag: &str,
    lookups: usize,
) -> [mockito::Mock; 2] {
    let tag_page = format!("{releases_path}/tag/{tag}");
    [
        server
            .mock("HEAD", format!("{releases_path}/latest").as_str())
            .with_status(302)
            .with_header("location", &tag_page)
            .expect(lookups)
            .create(),
        server
            .mock("HEAD", tag_page.as_str())
            .with_status(200)
            .create(),
    ]
}
