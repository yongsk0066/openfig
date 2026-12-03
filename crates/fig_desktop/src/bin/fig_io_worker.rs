//! Isolated I/O executor. Only inherited-pipe requests from the owning process are accepted:
//! `--stdio` executes one disposable command/directory job, while `--dir-worker` serves repeated
//! read-only directory listings over stdin/stdout until closed or reaped.
fn main() -> std::process::ExitCode {
    use nix::sys::signal::{
        Signal,
        killpg,
    };
    use nix::unistd::{
        getpgrp,
        getpid,
        getppid,
    };
    let parent = getppid();
    let group = getpgrp();
    let mode = std::env::args().nth(1);
    let is_dir_worker = match mode.as_deref() {
        Some("--stdio") => false,
        Some("--dir-worker") => true,
        _ => return std::process::ExitCode::FAILURE,
    };
    if parent.as_raw() <= 1 || group != getpid() {
        return std::process::ExitCode::FAILURE;
    }
    if std::thread::Builder::new()
        .name("parent-watch".into())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if getppid() != parent {
                    let _ = killpg(group, Signal::SIGKILL);
                }
            }
        })
        .is_err()
    {
        return std::process::ExitCode::FAILURE;
    }
    let result = if is_dir_worker {
        fig_shell_ipc::process::serve_directory_loop()
    } else {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .and_then(|runtime| runtime.block_on(fig_shell_ipc::process::serve()))
    };
    if result.is_ok() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
