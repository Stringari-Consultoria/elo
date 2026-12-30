// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Iniciar o Elo junto com o computador, por usuário e sem administrador:
//!
//! - Linux: `~/.config/autostart/br.com.stringari.elo.desktop` (XDG); como Flatpak, o
//!   portal Background grava o arquivo pelo Elo (ver [`imp::flatpak`]);
//! - macOS: `~/Library/LaunchAgents/br.com.stringari.elo.plist` (LaunchAgent);
//! - Windows: valor `Elo` em `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//!   (instalado pela Microsoft Store: a tarefa de inicialização do pacote,
//!   em [`crate::store`]).
//!
//! O Elo aberto assim recebe [`ARG`] e começa minimizado.

use std::path::PathBuf;

/// Argumento da abertura automática.
pub const ARG: &str = "--segundo-plano";

#[cfg(any(target_os = "linux", target_os = "macos"))]
/// Identificador (o Elo Cliente tem o seu: os dois podem iniciar com o sistema).
fn id() -> &'static str {
    if crate::variant::client_build() { "br.com.stringari.elo-cliente" } else { "br.com.stringari.elo" }
}

fn exe() -> Result<PathBuf, String> {
    let p = std::env::current_exe().map_err(|e| format!("caminho do Elo: {e}"))?;
    // No Windows, canonicalize gera "\\?\C:\..."; lá o caminho já é absoluto.
    #[cfg(not(target_os = "windows"))]
    let p = std::fs::canonicalize(&p).unwrap_or(p);
    // Rodando de dentro do .dmg ainda montado: o caminho some ao ejetar.
    #[cfg(target_os = "macos")]
    if p.starts_with("/Volumes") {
        return Err("arraste o Elo para Aplicativos e abra de lá antes de ligar esta opção".into());
    }
    Ok(p)
}

/// Liga ou desliga.
pub fn set(on: bool) -> Result<(), String> {
    imp::set(on)
}

/// Se está ligado (consulta o sistema).
pub fn enabled() -> bool {
    imp::enabled()
}

/// Atualiza o caminho registrado se o Elo mudou de lugar (ex.: atualização).
pub fn refresh() {
    if enabled() {
        let _ = set(true);
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;

    fn file() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().join(".config")))?;
        Some(base.join("autostart").join(format!("{}.desktop", id())))
    }

    /// Aspas da especificação de .desktop (Exec).
    fn quote(s: &str) -> String {
        let mut q = String::from("\"");
        for c in s.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                q.push('\\');
            }
            q.push(c);
        }
        q.push('"');
        q
    }

    pub fn set(on: bool) -> Result<(), String> {
        if elo_core::flatpak::active() {
            return flatpak::set(on);
        }
        let f = file().ok_or("pasta de configuração do usuário não encontrada")?;
        if !on {
            return match std::fs::remove_file(&f) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("{}: {e}", f.display())),
            };
        }
        let exe = exe()?;
        let data = format!(
            "[Desktop Entry]\nType=Application\nName={}\nComment=Acesso remoto\nExec={} {ARG}\nIcon={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            crate::variant::app_name(),
            quote(&exe.to_string_lossy()),
            id()
        );
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(&f, data).map_err(|e| format!("{}: {e}", f.display()))
    }

    pub fn enabled() -> bool {
        if elo_core::flatpak::active() {
            return flatpak::enabled();
        }
        file().and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|t| !t.lines().any(|l| l.trim() == "Hidden=true"))
    }

    /// Flatpak: o arquivo de início automático fica fora da caixa de areia; quem grava é o
    /// sistema, pelo portal Background. O portal não diz se está ligado: o Elo guarda a
    /// última escolha na própria pasta.
    pub mod flatpak {
        use std::path::PathBuf;

        fn marker() -> PathBuf {
            crate::settings::config_dir().join("inicio-automatico")
        }

        pub fn enabled() -> bool {
            marker().exists()
        }

        fn mark(on: bool) {
            let f = marker();
            if on {
                if let Some(d) = f.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(&f, b"");
            } else {
                let _ = std::fs::remove_file(&f);
            }
        }

        /// Guarda a escolha já e pede ao portal numa thread: na primeira vez o sistema pode
        /// perguntar ao usuário, e a janela não pode travar esperando. Se o sistema
        /// recusar, desfaz a escolha.
        pub fn set(on: bool) -> Result<(), String> {
            mark(on);
            let exe = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "elo".into());
            let command = vec![exe, super::super::ARG.to_string()];
            let _ = std::thread::Builder::new().name("elo-inicio-automatico".into()).spawn(move || {
                let reason = t!("Ficar na bandeja e abrir junto com o computador, para receber acessos.");
                match elo_core::flatpak::request_background(on, &command, reason) {
                    Ok(ligado) if ligado == on => {}
                    Ok(_) => {
                        eprintln!("[início automático] {}", t!("o sistema não deixou o Elo abrir com o computador"));
                        mark(!on);
                    }
                    Err(e) => {
                        eprintln!("[início automático] portal Background: {e}");
                        mark(!on);
                    }
                }
            });
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    fn file() -> Option<PathBuf> {
        directories::BaseDirs::new().map(|d| d.home_dir().join("Library/LaunchAgents").join(format!("{}.plist", id())))
    }

    fn xml(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
    }

    pub fn set(on: bool) -> Result<(), String> {
        let f = file().ok_or("pasta do usuário não encontrada")?;
        if !on {
            return match std::fs::remove_file(&f) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("{}: {e}", f.display())),
            };
        }
        let exe = exe()?;
        let id = id();
        let data = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{id}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
        <string>{ARG}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#,
            xml(&exe.to_string_lossy())
        );
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(&f, data).map_err(|e| format!("{}: {e}", f.display()))
    }

    pub fn enabled() -> bool {
        file().is_some_and(|f| f.exists())
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    pub fn set(on: bool) -> Result<(), String> {
        if crate::store::packaged() {
            return crate::store::set_startup(on);
        }
        let name = crate::variant::app_name();
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN).map_err(|e| format!("registro: {e}"))?;
        if !on {
            return match key.delete_value(name) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("registro: {e}")),
            };
        }
        let value = format!("\"{}\" {ARG}", exe()?.display());
        key.set_value(name, &value).map_err(|e| format!("registro: {e}"))
    }

    pub fn enabled() -> bool {
        if crate::store::packaged() {
            return crate::store::startup_enabled();
        }
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN, KEY_READ).and_then(|k| k.get_value::<String, _>(crate::variant::app_name())).is_ok()
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod imp {
    pub fn set(_: bool) -> Result<(), String> {
        Err("não disponível neste sistema".into())
    }
    pub fn enabled() -> bool {
        false
    }
}
