// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Conexão de controle com o servidor: mantém o ID online, recebe convites e
//! pede conexões. Reconecta sozinha.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use elo_proto::ctrl::{FromServer, Manage, OrgInfo, Overview, Registration, SsoStart, ToServer};
use elo_proto::frame::write_frame;

use crate::net::{Framer, ServerCfg, connect};

#[derive(Debug, Clone)]
pub enum Event {
    Connecting,
    Online { id: String },
    Offline { reason: String },
    Incoming { session: u64, secret: [u8; 16], from_id: String, from_name: String },
    SessionReady { session: u64, secret: [u8; 16], target_name: String, target_os: String },
    Declined,
    Error(String),
    /// Pedido de Wake-on-LAN enviado (`relays`: computadores da rede do alvo que mandaram).
    WakeSent { target: String, relays: u32 },
    /// Recursos do servidor (logo depois de `Online`; vazio em servidores antigos).
    Features(Vec<String>),
    /// Elo Cliente: ligado à empresa. `ca`: chave pública dos técnicos (hex).
    Company { name: String, ca: String },
    /// Técnico: entrou (guarde o token).
    LoggedIn { user: String, name: String, admin: bool, token: String },
    /// O servidor ainda não tem técnicos: crie o administrador com o código de primeiro acesso.
    NeedsSetup,
    /// Usuário/senha errados, conta removida ou entrada expirada.
    AuthError(String),
    /// Elo Cliente: situação do pedido de ajuda (`None` = na fila).
    HelpStatus { taken_by: Option<String> },
    Overview(Box<Overview>),
    /// Servidor fechado da organização: falta o código de acesso (`wrong`:
    /// o código mandado não vale). A conexão espera um código novo
    /// (`SetIdentity`) em vez de tentar de novo sozinha.
    AccessRequired { org: String, wrong: bool },
    /// Pedido de entrada na organização aguardando aprovação (guarde o token).
    Pending { user: String, name: String, token: String },
    /// Administradores: a organização e os pedidos de entrada.
    Org(Box<OrgInfo>),
    /// Dados para abrir o login da organização no navegador.
    Sso(Box<SsoStart>),
    /// Aparelho: código de suporte para mostrar na tela (até `expires`).
    SupportCode { code: String, expires: u64 },
    /// Técnico: o aparelho do código de suporte digitado.
    SupportFound { code: String, id: String, name: String },
    /// Técnico: código para passar à pessoa (até `expires`).
    TechCode { code: String, expires: u64 },
    /// Aparelho: o código do técnico valeu; só ele (`user`) entra com o código.
    TechClaimed { code: String, user: String, name: String },
}

/// Quem é este app para o servidor, além do ID: computador de uma empresa
/// (Elo Cliente) e/ou técnico logado. Vale também para as reconexões.
#[derive(Debug, Clone, Default)]
pub struct Identity {
    /// Empresa e chave do convite.
    pub company: Option<(String, String)>,
    /// Token de uma entrada de técnico.
    pub tech_token: Option<String>,
    /// Chave pública deste app de técnico (hex), para a aprovação.
    pub tech_key: String,
    /// Código de acesso do servidor fechado da organização.
    pub access: String,
}

#[derive(Debug, Clone)]
pub enum Command {
    Connect { target: String },
    Decline { session: u64 },
    /// Ligar um computador desligado (Wake-on-LAN).
    Wake { target: String },
    /// Troca de servidor.
    Reconfigure(ServerCfg),
    Quit,
    /// Técnico: entrar (com `setup`, cria o primeiro administrador).
    Login { user: String, password: String, setup: Option<String>, name: String },
    Logout,
    Manage(Manage),
    /// Elo Cliente: pedir ajuda / desistir.
    RequestHelp(String),
    CancelHelp,
    /// Troca a identidade (empresa do convite, token de técnico, código de acesso).
    SetIdentity(Identity),
    /// Pedir para entrar na organização dona do servidor.
    Register(Registration),
    /// Entrar pela conta da organização: pede os dados do provedor (`Event::Sso`)...
    SsoStart,
    /// ...e manda o token de identidade que ele devolveu.
    SsoLogin { id_token: String },
    /// Aparelho de empresa: "Solicitar suporte" com código na tela
    /// (`Event::SupportCode`). `CancelHelp` apaga o código.
    SupportCode,
    /// Técnico: acha o aparelho pelo código de suporte (`Event::SupportFound`).
    FindSupport(String),
    /// Técnico: gera um código para passar à pessoa (`Event::TechCode`).
    TechCode,
    /// Aparelho de empresa: o código que o técnico passou (`Event::TechClaimed`).
    ClaimTechCode { code: String, message: String },
}

pub struct Control {
    pub tx: Sender<Command>,
    pub rx: Receiver<Event>,
}

/// Testa um servidor: conecta, apresenta-se e devolve o ID que ele atribui a
/// este dispositivo (igual ao atual = é o mesmo servidor). Bloqueia até 15 s.
pub fn probe(cfg: &ServerCfg, token: &[u8; 32], name: &str) -> Result<String, String> {
    probe_with(cfg, token, name, "")
}

/// Como `probe`, mandando o código de acesso se o servidor for fechado.
pub fn probe_with(cfg: &ServerCfg, token: &[u8; 32], name: &str, access: &str) -> Result<String, String> {
    let mut c = connect(cfg)?;
    let hello = ToServer::Hello { token: *token, name: name.to_string(), os: crate::platform::os_name(), version: elo_proto::PROTOCOL_VERSION, mac: crate::platform::mac_address() };
    write_frame(&mut c, &postcard::to_stdvec(&hello).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    c.set_read_timeout(Some(Duration::from_secs(10)));
    loop {
        let f = elo_proto::frame::read_frame(&mut c).map_err(|e| format!("sem resposta do servidor: {e}"))?;
        match postcard::from_bytes::<FromServer>(&f) {
            Ok(FromServer::Welcome { id }) => return Ok(id),
            Ok(FromServer::Error { message, .. }) => return Err(message),
            Ok(FromServer::AccessRequired { org }) if access.trim().is_empty() => return Err(access_needed(&org)),
            Ok(FromServer::AccessRequired { .. }) => {
                let m = ToServer::Access { code: access.to_string(), invite: None, tech_token: None };
                write_frame(&mut c, &postcard::to_stdvec(&m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            }
            _ => return Err("resposta inesperada (não parece um servidor do Elo)".into()),
        }
    }
}

/// Aviso de servidor fechado sem código.
pub fn access_needed(org: &str) -> String {
    if org.is_empty() {
        "este servidor é fechado: informe o código de acesso da organização".into()
    } else {
        format!("este servidor é da organização {org}: informe o código de acesso dela")
    }
}

/// Inicia a thread de controle.
pub fn start(cfg: ServerCfg, token: [u8; 32], name: String) -> Control {
    start_with(cfg, token, name, Identity::default())
}

/// Como `start`, já com a identidade (empresa e/ou técnico).
pub fn start_with(cfg: ServerCfg, token: [u8; 32], name: String, ident: Identity) -> Control {
    let (ctx, crx) = channel::<Command>();
    let (etx, erx) = channel::<Event>();
    std::thread::Builder::new()
        .name("elo-controle".into())
        .spawn(move || run(cfg, token, name, ident, crx, etx))
        .expect("thread");
    Control { tx: ctx, rx: erx }
}

fn run(mut cfg: ServerCfg, token: [u8; 32], name: String, mut ident: Identity, rx: Receiver<Command>, tx: Sender<Event>) {
    let mut backoff = 1u64;
    loop {
        let _ = tx.send(Event::Connecting);
        let mut blocked = false;
        match session(&cfg, &token, &name, &mut ident, &rx, &tx, &mut blocked) {
            Ok(Some(new)) => {
                cfg = new;
                backoff = 1;
                continue;
            }
            Ok(None) => return,
            Err(e) => {
                let _ = tx.send(Event::Offline { reason: e });
            }
        }
        // Sem o código de acesso certo, tentar de novo não adianta (e enche o
        // registro do servidor): espera um código novo ou outro servidor.
        if blocked {
            loop {
                match rx.recv() {
                    Err(_) | Ok(Command::Quit) => return,
                    Ok(Command::Reconfigure(c)) => {
                        cfg = c;
                        break;
                    }
                    Ok(Command::SetIdentity(i)) => {
                        ident = i;
                        break;
                    }
                    Ok(Command::Logout) => ident.tech_token = None,
                    Ok(Command::Connect { .. }) | Ok(Command::Login { .. }) | Ok(Command::RequestHelp(_)) | Ok(Command::Register(_)) | Ok(Command::SsoStart) | Ok(Command::SsoLogin { .. }) | Ok(Command::SupportCode) | Ok(Command::FindSupport(_)) | Ok(Command::TechCode) | Ok(Command::ClaimTechCode { .. }) => {
                        let _ = tx.send(Event::Error("sem conexão com o servidor".into()));
                    }
                    Ok(_) => {}
                }
            }
            backoff = 1;
            continue;
        }
        // Espera, mas atende comandos (troca de servidor, sair).
        let until = Instant::now() + Duration::from_secs(backoff);
        while Instant::now() < until {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Command::Quit) => return,
                Ok(Command::Reconfigure(c)) => {
                    cfg = c;
                    break;
                }
                Ok(Command::Connect { .. }) | Ok(Command::Login { .. }) | Ok(Command::RequestHelp(_)) | Ok(Command::Register(_)) | Ok(Command::SsoStart) | Ok(Command::SsoLogin { .. }) | Ok(Command::SupportCode) | Ok(Command::FindSupport(_)) | Ok(Command::TechCode) | Ok(Command::ClaimTechCode { .. }) => {
                    let _ = tx.send(Event::Error("sem conexão com o servidor".into()));
                }
                Ok(Command::SetIdentity(i)) => ident = i,
                Ok(Command::Logout) => ident.tech_token = None,
                _ => {}
            }
        }
        backoff = (backoff * 2).min(30);
    }
}

/// Uma conexão. `Ok(Some(cfg))` = reconectar em outro servidor; `Ok(None)` = sair.
/// `blocked`: o servidor fechado recusou a entrada (falta o código ou ele não vale).
fn session(cfg: &ServerCfg, token: &[u8; 32], name: &str, ident: &mut Identity, rx: &Receiver<Command>, tx: &Sender<Event>, blocked: &mut bool) -> Result<Option<ServerCfg>, String> {
    let mut c = connect(cfg)?;
    let hello = ToServer::Hello { token: *token, name: name.to_string(), os: crate::platform::os_name(), version: elo_proto::PROTOCOL_VERSION, mac: crate::platform::mac_address() };
    write_frame(&mut c, &postcard::to_stdvec(&hello).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    c.set_read_timeout(Some(Duration::from_millis(100)));
    let mut fr = Framer::new();
    let mut last_ping = Instant::now();
    let mut last_rx = Instant::now();
    let send = |c: &mut crate::net::Conn, m: &ToServer| -> Result<(), String> { write_frame(c, &postcard::to_stdvec(m).map_err(|e| e.to_string())?).map_err(|e| e.to_string()) };
    // Servidor com "empresas"? (só então as mensagens novas podem ir).
    let mut enterprise = false;
    // Servidor com "organizacao"? E o nome dela, se o servidor pediu o código.
    let mut org = false;
    let mut org_name = String::new();
    // Servidor com "codigo-suporte"?
    let mut support = false;
    // Servidor com "codigo-tecnico"?
    let mut tech_code = false;
    loop {
        while let Ok(cmd) = rx.try_recv() {
            let needs = |what: &str| -> Result<(), String> {
                let _ = tx.send(Event::Error(format!("este servidor do Elo é de uma versão antiga e não tem {what}: atualize-o")));
                Ok(())
            };
            match cmd {
                Command::Quit => return Ok(None),
                Command::Reconfigure(n) => return Ok(Some(n)),
                Command::Connect { target } => send(&mut c, &ToServer::Connect { target, from_name: name.to_string() })?,
                Command::Decline { session } => send(&mut c, &ToServer::Decline { session })?,
                Command::Wake { target } => send(&mut c, &ToServer::Wake { target })?,
                Command::SetIdentity(i) => {
                    if enterprise && let Some((company, key)) = i.company.clone().filter(|_| i.company != ident.company) {
                        send(&mut c, &ToServer::JoinCompany { company, key })?;
                    }
                    *ident = i;
                }
                Command::Login { user, password, setup, name } if enterprise => send(&mut c, &ToServer::Login { user, password, setup, name, key: ident.tech_key.clone() })?,
                Command::Login { .. } => needs("contas de técnico")?,
                Command::Logout => {
                    ident.tech_token = None;
                    if enterprise {
                        send(&mut c, &ToServer::Logout)?;
                    }
                }
                Command::Manage(Manage::SetOrg { .. } | Manage::NewOrgCode | Manage::Approve { .. } | Manage::Reject { .. }) if !org => needs("organização")?,
                Command::Manage(m) if enterprise => send(&mut c, &ToServer::Manage(m))?,
                Command::Register(r) if org => send(&mut c, &ToServer::Register(r))?,
                Command::Register(_) => needs("organização")?,
                Command::SsoStart if org => send(&mut c, &ToServer::SsoStart)?,
                Command::SsoLogin { id_token } if org => send(&mut c, &ToServer::SsoLogin { id_token, key: ident.tech_key.clone() })?,
                Command::SsoStart | Command::SsoLogin { .. } => needs("login pela conta da organização")?,
                Command::RequestHelp(message) if enterprise => send(&mut c, &ToServer::RequestHelp { message })?,
                Command::CancelHelp if enterprise => send(&mut c, &ToServer::CancelHelp)?,
                Command::SupportCode if support => send(&mut c, &ToServer::SupportCode)?,
                Command::FindSupport(code) if support => send(&mut c, &ToServer::FindSupport { code })?,
                Command::SupportCode | Command::FindSupport(_) => needs("código de suporte")?,
                Command::TechCode if tech_code => send(&mut c, &ToServer::TechCode)?,
                Command::ClaimTechCode { code, message } if tech_code => send(&mut c, &ToServer::ClaimTechCode { code, message })?,
                Command::TechCode | Command::ClaimTechCode { .. } => needs("código do técnico")?,
                Command::Manage(_) | Command::RequestHelp(_) | Command::CancelHelp => needs("empresas")?,
            }
        }
        match fr.poll(&mut c) {
            Ok(Some(f)) => {
                last_rx = Instant::now();
                let Ok((m, rest)) = postcard::take_from_bytes::<FromServer>(&f) else { continue };
                let ev = match m {
                    FromServer::Welcome { id } => {
                        let features: Vec<String> = if rest.is_empty() { Vec::new() } else { postcard::from_bytes(rest).unwrap_or_default() };
                        enterprise = features.iter().any(|f| f == "empresas");
                        org = features.iter().any(|f| f == "organizacao");
                        support = features.iter().any(|f| f == elo_proto::ctrl::FEATURE_SUPPORT_CODE);
                        tech_code = features.iter().any(|f| f == elo_proto::ctrl::FEATURE_TECH_CODE);
                        let _ = tx.send(Event::Online { id });
                        let _ = tx.send(Event::Features(features));
                        if enterprise {
                            if let Some((company, key)) = ident.company.clone() {
                                send(&mut c, &ToServer::JoinCompany { company, key })?;
                            }
                            if let Some(token) = ident.tech_token.clone() {
                                send(&mut c, &ToServer::Resume { token, key: ident.tech_key.clone() })?;
                            }
                        }
                        continue;
                    }
                    FromServer::Company { name, ca } => Event::Company { name, ca },
                    FromServer::LoggedIn { user, name, admin, token } => {
                        ident.tech_token = Some(token.clone());
                        Event::LoggedIn { user, name, admin, token }
                    }
                    FromServer::NeedsSetup => Event::NeedsSetup,
                    FromServer::HelpStatus { taken_by } => Event::HelpStatus { taken_by },
                    FromServer::Overview(o) => Event::Overview(Box::new(o)),
                    FromServer::Incoming { session, secret, from_id, from_name } => Event::Incoming { session, secret, from_id, from_name: elo_proto::plain_text(&from_name, 80) },
                    FromServer::SessionReady { session, secret, target_name, target_os } => Event::SessionReady { session, secret, target_name: elo_proto::plain_text(&target_name, 64), target_os: elo_proto::plain_text(&target_os, 64) },
                    FromServer::Declined { .. } => Event::Declined,
                    FromServer::Error { message, code } => {
                        if code == elo_proto::ctrl::ErrorCode::Version {
                            return Err(message);
                        }
                        if code == elo_proto::ctrl::ErrorCode::Access {
                            *blocked = true;
                            let _ = tx.send(Event::AccessRequired { org: org_name.clone(), wrong: true });
                            return Err(message);
                        }
                        if code == elo_proto::ctrl::ErrorCode::Auth {
                            Event::AuthError(message)
                        } else {
                            Event::Error(message)
                        }
                    }
                    FromServer::WakeRequest { mac } => {
                        // Estamos na rede do computador desligado: manda o pacote mágico.
                        let _ = elo_proto::ctrl::wake_on_lan(&mac);
                        continue;
                    }
                    FromServer::WakeSent { target, relays } => Event::WakeSent { target, relays },
                    FromServer::Pong | FromServer::Paired => continue,
                    FromServer::AccessRequired { org: o } => {
                        org_name = elo_proto::plain_text(&o, 80);
                        let invite = ident.company.clone();
                        let tech_token = ident.tech_token.clone();
                        if ident.access.trim().is_empty() && invite.is_none() && tech_token.is_none() {
                            *blocked = true;
                            let _ = tx.send(Event::AccessRequired { org: org_name.clone(), wrong: false });
                            return Err(access_needed(&org_name));
                        }
                        send(&mut c, &ToServer::Access { code: ident.access.clone(), invite, tech_token })?;
                        continue;
                    }
                    FromServer::Pending { user, name, token } => {
                        ident.tech_token = Some(token.clone());
                        Event::Pending { user, name: elo_proto::plain_text(&name, 80), token }
                    }
                    FromServer::Approved => {
                        if let Some(token) = ident.tech_token.clone() {
                            send(&mut c, &ToServer::Resume { token, key: ident.tech_key.clone() })?;
                        }
                        continue;
                    }
                    FromServer::Org(i) => Event::Org(Box::new(i)),
                    FromServer::Sso(s) => Event::Sso(Box::new(s)),
                    FromServer::SupportCode { code, expires } => Event::SupportCode { code, expires },
                    FromServer::SupportFound { code, id, name } => Event::SupportFound { code, id, name: elo_proto::plain_text(&name, 80) },
                    FromServer::TechCode { code, expires } => Event::TechCode { code, expires },
                    FromServer::TechClaimed { code, user, name } => Event::TechClaimed { code, user, name: elo_proto::plain_text(&name, 80) },
                };
                let _ = tx.send(ev);
            }
            Ok(None) => {}
            Err(e) => return Err(format!("conexão com o servidor caiu: {e}")),
        }
        if last_ping.elapsed() > Duration::from_secs(25) {
            send(&mut c, &ToServer::Ping)?;
            last_ping = Instant::now();
        }
        if last_rx.elapsed() > Duration::from_secs(70) {
            return Err("o servidor parou de responder".into());
        }
    }
}
