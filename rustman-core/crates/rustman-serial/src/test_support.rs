//! Opt-in integration fixture. Socat is a test executable, never a product dependency.
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
pub struct SocatPair {
    child: Child,
    pub directory: PathBuf,
    pub a: PathBuf,
    pub b: PathBuf,
}
impl SocatPair {
    pub fn spawn() -> Self {
        let executable = std::env::var("RUSTMAN_SOCAT")
            .expect("Run scripts/rustman/verify-serial.sh with installed socat");
        let root = PathBuf::from(
            std::env::var("RUSTMAN_SERIAL_FIXTURE_ROOT")
                .expect("External serial fixture directory"),
        );
        assert!(root.is_absolute());
        let directory = root.join(format!(
            "socat-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let a = directory.join("a");
        let b = directory.join("b");
        let log = std::fs::File::create(directory.join("socat.log")).unwrap();
        let child = Command::new(executable)
            .args([
                "-d",
                "-d",
                &format!("pty,raw,echo=0,link={}", a.display()),
                &format!("pty,raw,echo=0,link={}", b.display()),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut pair = Self {
            child,
            directory,
            a,
            b,
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pair.a.exists() || !pair.b.exists() {
            assert!(
                pair.child.try_wait().unwrap().is_none(),
                "socat exited: {}",
                pair.directory.display()
            );
            assert!(Instant::now() < deadline, "socat startup deadline");
            std::thread::sleep(Duration::from_millis(10));
        }
        pair
    }
    pub fn config(&self, second: bool) -> crate::SerialConfig {
        crate::SerialConfig {
            device: if second { &self.b } else { &self.a }
                .to_string_lossy()
                .into_owned(),
            virtual_port: true,
            ..Default::default()
        }
    }
}
impl Drop for SocatPair {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let result = self.child.wait();
        let _ = std::fs::write(
            self.directory.join("cleanup.txt"),
            format!("Owned socat reaped: {result:?}\n"),
        );
    }
}
