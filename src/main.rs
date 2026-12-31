mod gui;
mod updater;

fn main() -> anyhow::Result<()> {
    if updater::startup()? {
        return Ok(());
    }
    run_desktop()
}

fn run_desktop() -> anyhow::Result<()> {
    if std::env::args_os().nth(1).is_some_and(|argument| argument == "--build-identity") {
        println!("{}", if cfg!(feature = "acceptance") { "acceptance" } else { "desktop" });
        return Ok(());
    }
    #[cfg(feature = "acceptance")]
    {
        let directory = gui::installation::rustman_storage_dir().map_err(anyhow::Error::msg)?;
        if std::env::args_os().nth(1).is_some_and(|argument| argument == "--check-storage-isolation") {
            println!("{}", directory.display());
            return Ok(());
        }
    }
    let runtime = desktop_runtime()?;
    // GPUI owns the main loop. Entering, rather than blocking on, Tokio keeps
    // GPUI-polled futures outside Tokio's cooperative task budget.
    let _runtime_guard = runtime.enter();
    gui::run::run_native_gui()
}

fn desktop_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
}
