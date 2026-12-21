//! Whether a Winlogon `Shell` value is ours. `rs-shell --enable` writes the exe's own path there
//! (HKCU, this user only); uninstalling rust-explorer deletes that exe, so a value still pointing at
//! it would leave the next sign-in with no shell at all. Only our value is removed — another shell
//! the user chose stays. Pure logic, own test target (see the root Cargo.toml).

/// True when `shell` (a Winlogon Shell value: a path, maybe quoted, maybe with arguments) starts
/// rs-shell.exe. The file name must match exactly, so `my-rs-shell.exe` or a folder named
/// `rs-shell.exe` in the middle of a path do not count.
pub(crate) fn shell_is_rs_shell(shell: &str) -> bool {
    // --enable writes the path unquoted, and "C:\Program Files\..." contains a space, so the exe
    // cannot be split off at whitespace: find the file name as a whole path component instead,
    // followed by the end, a quote or arguments — never by another path separator.
    let low = shell.trim().to_ascii_lowercase();
    low.match_indices("rs-shell.exe").any(|(i, name)| {
        let before_ok = i == 0 || matches!(low.as_bytes()[i - 1], b'\\' | b'/' | b'"');
        let after = low.as_bytes().get(i + name.len());
        before_ok && after.is_none_or(|c| matches!(c, b' ' | b'\t' | b'"'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_shell_value_is_recognised_in_its_written_forms() {
        assert!(shell_is_rs_shell(r"C:\Program Files\rust-explorer\rs-shell.exe"));
        assert!(shell_is_rs_shell(r#""C:\Program Files\rust-explorer\rs-shell.exe""#));
        assert!(shell_is_rs_shell(r"C:\Users\u\AppData\Local\plugin-launcher\bin\rs-shell.exe --overlay"));
        assert!(shell_is_rs_shell(r"C:\Program Files\rust-explorer\rs-shell.exe --overlay")); // unquoted, spaces in the path
        assert!(shell_is_rs_shell("RS-SHELL.EXE"));
    }

    #[test]
    fn another_shell_is_left_alone() {
        assert!(!shell_is_rs_shell("explorer.exe"));
        assert!(!shell_is_rs_shell(r"C:\Windows\explorer.exe"));
        assert!(!shell_is_rs_shell(r"C:\Tools\my-rs-shell.exe"));
        assert!(!shell_is_rs_shell(r"C:\rs-shell.exe\other.exe"));
        assert!(!shell_is_rs_shell(""));
    }
}
