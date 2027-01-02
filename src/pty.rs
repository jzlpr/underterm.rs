use anyhow::{Context, Result};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

pub struct ShellPty {
    master: Box<dyn MasterPty>,
    writer: Box<dyn Write + Send>,
    _child: Box<dyn Child + Send + Sync>,
    output: Receiver<Vec<u8>>,
}

impl ShellPty {
    pub fn spawn(rows: usize, columns: usize, configured_shell: Option<&str>) -> Result<Self> {
        let system = native_pty_system();
        let pair = system
            .openpty(PtySize {
                rows: rows as u16,
                cols: columns as u16,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("open PTY")?;

        let shell = configured_shell
            .map(str::to_owned)
            .or_else(|| std::env::var("SHELL").ok())
            .unwrap_or_else(|| "/bin/sh".to_owned());
        let mut command = CommandBuilder::new(shell);
        // Use the port's entry only when ncurses can resolve it. A checkout
        // remains usable before the local installer has been run.
        let own_terminfo = std::process::Command::new("infocmp")
            .args(["-x", "underterm-rs-256color"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        command.env(
            "TERM",
            if own_terminfo {
                "underterm-rs-256color"
            } else {
                "xterm-256color"
            },
        );
        command.env("TERM_PROGRAM", "underterm.rs");
        command.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        command.env("COLORTERM", "truecolor");
        let child = pair.slave.spawn_command(command).context("spawn shell")?;
        let mut reader = pair.master.try_clone_reader().context("clone PTY reader")?;
        let writer = pair.master.take_writer().context("take PTY writer")?;
        let (sender, output) = mpsc::channel();
        thread::Builder::new()
            .name("underterm-pty-reader".into())
            .spawn(move || {
                let mut bytes = [0_u8; 8192];
                loop {
                    match reader.read(&mut bytes) {
                        Ok(0) => break,
                        Ok(length) => {
                            if sender.send(bytes[..length].to_vec()).is_err() {
                                break;
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })
            .context("start PTY reader")?;

        Ok(Self {
            master: pair.master,
            writer,
            _child: child,
            output,
        })
    }

    pub fn try_read(&self) -> Option<Vec<u8>> {
        match self.output.try_recv() {
            Ok(bytes) => Some(bytes),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.writer.write_all(bytes)?;
        self.writer.flush()
    }

    pub fn resize(&self, rows: usize, columns: usize) -> Result<()> {
        self.master
            .resize(PtySize {
                rows: rows as u16,
                cols: columns as u16,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("resize PTY")
    }
}
