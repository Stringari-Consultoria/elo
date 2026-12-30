// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Fim da sessão: ao desligar, reiniciar ou sair da conta, o Elo fecha na hora, em vez de
//! esperar o sistema derrubar a janela (sem a tela, a janela quebra e o sistema avisa que
//! não conseguiu fechar o Elo).
//!
//! Escuta dois avisos, cada um num D-Bus:
//! - logind (barramento do sistema): `PrepareForShutdown`, antes de desligar ou reiniciar.
//!   O Elo pede uma trava de atraso ("delay"), então o aviso chega antes de a sessão acabar;
//!   a trava some sozinha quando o processo sai.
//! - gerenciador de sessão do GNOME: o Elo se registra como cliente e responde na hora a
//!   "posso sair?" (`QueryEndSession`) e sai em `EndSession` ou `Stop` (sair da conta).
//!
//! - Flatpak: o gerenciador de sessão fica fora da caixa de areia; no lugar dele, o portal
//!   Inhibit (`CreateMonitor`) avisa que a sessão vai acabar (`StateChanged`), e o Elo
//!   responde "pode sair" (`QueryEndResponse`) e sai quando ela está acabando.
//!
//! Sem um dos dois (outro ambiente, sem logind), vale o outro; sem nenhum, nada muda.

use ashpd::zbus::{Connection, OwnedFd, OwnedObjectPath};
use futures_util::StreamExt;

const LOGIN1: &str = "org.freedesktop.login1";
const LOGIN1_PATH: &str = "/org/freedesktop/login1";
const LOGIN1_MANAGER: &str = "org.freedesktop.login1.Manager";
const GSM: &str = "org.gnome.SessionManager";
const GSM_PATH: &str = "/org/gnome/SessionManager";
const GSM_CLIENT: &str = "org.gnome.SessionManager.ClientPrivate";

/// Começa a escutar, numa thread própria. `app_id` é o nome do arquivo .desktop sem a
/// extensão. `sair` roda uma vez, quando a sessão está acabando (ele deve encerrar o processo
/// na hora, sem as rotinas de saída do C: a janela ainda está desenhando em outra thread).
pub fn watch(app_id: &'static str, sair: impl Fn() + Send + Sync + 'static) {
    let _ = std::thread::Builder::new().name("elo-fim-da-sessao".into()).spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        rt.block_on(async move {
            tokio::select! {
                motivo = desligando() => eprintln!("[sessão] {motivo}: fechando o Elo"),
                motivo = async {
                    if crate::flatpak::active() { saindo_da_conta_portal().await } else { saindo_da_conta(app_id).await }
                } => eprintln!("[sessão] {motivo}: fechando o Elo"),
            }
        });
        sair();
    });
}

/// Espera para sempre (quando um dos avisos não existe neste sistema).
async fn nunca(erro: String, de: &str) -> &'static str {
    eprintln!("[sessão] sem o aviso de {de}: {erro}");
    std::future::pending().await
}

/// logind: volta quando o computador vai desligar ou reiniciar.
async fn desligando() -> &'static str {
    let r = async {
        let conn = Connection::system().await.map_err(|e| e.to_string())?;
        let p = crate::mutter::proxy(&conn, LOGIN1, LOGIN1_PATH, LOGIN1_MANAGER).await?;
        // Inscreve antes de pedir a trava: o aviso não escapa entre um e outro.
        let sinais = p.receive_signal("PrepareForShutdown").await.map_err(|e| e.to_string())?;
        let trava: OwnedFd =
            p.call("Inhibit", &("shutdown", "Elo", "Fechar o Elo antes de desligar", "delay")).await.map_err(|e| e.to_string())?;
        Ok::<_, String>((conn, sinais, trava))
    }
    .await;
    let (_conn, mut sinais, _trava) = match r {
        Ok(x) => x,
        Err(e) => return nunca(e, "desligar (logind)").await,
    };
    while let Some(m) = sinais.next().await {
        if m.body().deserialize::<bool>().unwrap_or(false) {
            return "o computador vai desligar ou reiniciar";
        }
    }
    nunca("o logind fechou a conexão".into(), "desligar (logind)").await
}

/// Gerenciador de sessão do GNOME: volta quando a sessão vai acabar (sair da conta,
/// desligar ou reiniciar pelo menu do GNOME).
async fn saindo_da_conta(app_id: &'static str) -> &'static str {
    let r = async {
        let conn = Connection::session().await.map_err(|e| e.to_string())?;
        let gsm = crate::mutter::proxy(&conn, GSM, GSM_PATH, GSM).await?;
        // O GNOME passa este código a quem ele mesmo abriu (início automático).
        let inicio = std::env::var("DESKTOP_AUTOSTART_ID").unwrap_or_default();
        let caminho: OwnedObjectPath = gsm.call("RegisterClient", &(app_id, inicio.as_str())).await.map_err(|e| e.to_string())?;
        let cliente = crate::mutter::proxy(&conn, GSM, caminho, GSM_CLIENT).await?;
        let pergunta = cliente.receive_signal("QueryEndSession").await.map_err(|e| e.to_string())?;
        let fim = cliente.receive_signal("EndSession").await.map_err(|e| e.to_string())?;
        let parar = cliente.receive_signal("Stop").await.map_err(|e| e.to_string())?;
        Ok::<_, String>((conn, cliente, pergunta, fim, parar))
    }
    .await;
    let (_conn, cliente, mut pergunta, mut fim, mut parar) = match r {
        Ok(x) => x,
        Err(e) => return nunca(e, "sair da conta (GNOME)").await,
    };
    loop {
        tokio::select! {
            Some(_) = pergunta.next() => {
                // Nada a salvar: pode sair. Sem esta resposta, o GNOME diz que o Elo não respondeu.
                let _ = cliente.call::<_, _, ()>("EndSessionResponse", &(true, "")).await;
            }
            Some(_) = fim.next() => {
                let _ = cliente.call::<_, _, ()>("EndSessionResponse", &(true, "")).await;
                return "a sessão vai acabar";
            }
            Some(_) = parar.next() => return "a sessão pediu para o Elo parar",
            else => return nunca("o gerenciador de sessão fechou a conexão".into(), "sair da conta (GNOME)").await,
        }
    }
}

/// Portal Inhibit (Flatpak): volta quando a sessão está acabando (sair da conta,
/// desligar ou reiniciar).
async fn saindo_da_conta_portal() -> &'static str {
    use ashpd::desktop::inhibit::{InhibitProxy, SessionState};
    let r = async {
        let portal = InhibitProxy::new().await.map_err(|e| e.to_string())?;
        // Inscreve antes de criar o monitor: o primeiro aviso não escapa.
        let estados = portal.receive_state_changed().await.map_err(|e| e.to_string())?;
        let monitor = portal.create_monitor(None, Default::default()).await.map_err(|e| e.to_string())?;
        Ok::<_, String>((portal, estados, monitor))
    }
    .await;
    let (portal, mut estados, monitor) = match r {
        Ok(x) => x,
        Err(e) => return nunca(e, "sair da conta (portal)").await,
    };
    while let Some(e) = estados.next().await {
        match e.session_state() {
            // "Posso sair?": nada a salvar. Se a pessoa cancelar, volta a Running.
            SessionState::QueryEnd => {
                let _ = portal.query_end_response(&monitor).await;
            }
            SessionState::Ending => return "a sessão vai acabar",
            SessionState::Running => {}
        }
    }
    nunca("o portal fechou a conexão".into(), "sair da conta (portal)").await
}
