//! Processos filhos que morrem junto com quem os criou.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// Encerra o processo e seus descendentes ao sair de escopo.
pub struct Guard(Child);

impl Guard {
    pub fn spawn(cmd: &mut Command) -> std::io::Result<Guard> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.spawn().map(Guard)
    }
    pub fn child(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Já terminou: o pid pode ter sido reutilizado, não sinalizar.
        if matches!(self.0.try_wait(), Ok(Some(_))) {
            return;
        }
        #[cfg(not(unix))]
        {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
        #[cfg(unix)]
        {
            let pid = self.0.id() as i32;
            unsafe { libc::kill(-pid, libc::SIGTERM) };
            // Recolhe o processo sem travar a interface; insiste se ele ignorar o SIGTERM.
            std::thread::spawn(move || {
                for i in 0..40 {
                    let mut status = 0;
                    if unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) } != 0 {
                        return;
                    }
                    if i == 20 {
                        unsafe { libc::kill(-pid, libc::SIGKILL) };
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
        }
    }
}

/// Chama `f` para cada linha, tolerando bytes que não sejam UTF-8.
pub fn each_line(reader: impl Read, mut f: impl FnMut(&str)) {
    let mut reader = BufReader::new(reader);
    let mut buf = vec![];
    while let Ok(n) = reader.read_until(b'\n', &mut buf) {
        if n == 0 {
            break;
        }
        f(String::from_utf8_lossy(&buf).trim_end());
        buf.clear();
    }
}

/// Procura um executável no PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    let direct = Path::new(name);
    if direct.components().count() > 1 {
        return direct.is_file().then(|| direct.to_path_buf());
    }
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| exts.iter().map(move |e| dir.join(format!("{name}{e}"))))
        .find(|p| p.is_file())
}
