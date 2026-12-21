// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Sistemas em que a captura da tela e o controle vêm de quem embute o Elo
//! (Android: o app em Kotlin entrega as imagens da tela e aplica os toques).
//! Quem embute instala a plataforma uma vez, antes da primeira sessão.

use std::sync::OnceLock;

use crate::platform::{Control, Screen};

pub trait Platform: Send + Sync {
    fn open_screen(&self) -> Result<Box<dyn Screen>, String>;
    fn open_control(&self) -> Result<Box<dyn Control>, String>;
    /// Nome do sistema mostrado a quem acessa ("Android").
    fn os_name(&self) -> String;
    /// Nome do aparelho.
    fn device_name(&self) -> String;
    /// Reinicia o aparelho (pedido de quem acessa); quem não sabe, recusa.
    fn restart(&self) -> Result<(), String> {
        Err("este aparelho não reinicia por aqui".into())
    }
    /// Último texto copiado no aparelho, se quem embute sabe (vai para quem
    /// acessa). `None`: não sabe.
    fn clipboard_get(&self) -> Option<String> {
        None
    }
    /// Põe na área de transferência do aparelho o texto que quem acessa
    /// copiou (para colar lá). `false`: não sabe.
    fn clipboard_set(&self, _text: &str) -> bool {
        false
    }
}

static PLATFORM: OnceLock<Box<dyn Platform>> = OnceLock::new();

/// Instala a plataforma. `false` se já havia uma.
pub fn install(p: Box<dyn Platform>) -> bool {
    PLATFORM.set(p).is_ok()
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn get() -> Result<&'static dyn Platform, String> {
    PLATFORM.get().map(|p| p.as_ref()).ok_or_else(|| "a captura da tela ainda não foi preparada neste aparelho".to_string())
}
