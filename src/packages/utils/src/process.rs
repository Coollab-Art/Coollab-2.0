/// A command running `program`, which on Windows opens no console window: the
/// release editor is a GUI app, so a bare `std::process::Command` would flash
/// one over it (`clippy.toml` refuses it).
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a command is made, with the flag that hides its console"
    )]
    #[cfg_attr(
        not(windows),
        expect(unused_mut, reason = "only Windows sets a flag on it")
    )]
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // `CREATE_NO_WINDOW`, from the Windows process creation flags.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}
