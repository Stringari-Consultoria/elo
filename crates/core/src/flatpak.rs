// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Elo instalado como Flatpak (ex.: Flathub). Dentro da caixa de areia o Elo não grava
//! fora da própria pasta nem mexe no sistema: o que precisa do sistema passa pelos
//! portais (`org.freedesktop.portal.*`).
//!
//! - Iniciar com o computador: portal Background (o sistema grava o arquivo de início
//!   automático por ele; [`request_background`]).
//! - Fim da sessão: portal Inhibit, em [`crate::fim`].
//! - Atualizações: chegam pelo Flatpak; o Elo não se atualiza sozinho.

/// ID do app quando roda como Flatpak (o `flatpak run` define `FLATPAK_ID`).
pub fn id() -> Option<String> {
    std::env::var("FLATPAK_ID").ok().filter(|s| !s.is_empty())
}

/// Roda como Flatpak?
pub fn active() -> bool {
    id().is_some()
}

/// Pede ao sistema para o Elo continuar rodando sem janela (na bandeja) e, com
/// `autostart`, abrir com `command` ao entrar na conta (`command[0]` é o executável
/// dentro do Flatpak). Bloqueia até a resposta: a primeira vez o sistema pode perguntar
/// ao usuário. Devolve se o início automático ficou ligado.
pub fn request_background(autostart: bool, command: &[String], reason: &str) -> Result<bool, String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    rt.block_on(async {
        let r = ashpd::desktop::background::Background::request()
            .reason(reason)
            .auto_start(autostart)
            .command(command)
            .dbus_activatable(false)
            .send()
            .await
            .map_err(|e| e.to_string())?
            .response()
            .map_err(|e| e.to_string())?;
        Ok(r.auto_start())
    })
}
