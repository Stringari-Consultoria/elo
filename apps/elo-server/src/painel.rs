// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Painel do servidor no navegador (`/painel`), na mesma porta dos apps.
//!
//! - Entram só os administradores da organização (usuário e senha de técnico
//!   administrador), com o mesmo limite de tentativas do app.
//! - A sessão é um cookie `HttpOnly` + `SameSite=Strict` de 8 horas; as ações
//!   exigem o cabeçalho `X-Elo-Painel` (outro site não consegue mandá-lo).
//! - Mostra quem está online, as sessões em andamento e as últimas, os
//!   técnicos, a organização e a atualização; nunca o conteúdo das sessões.
//! - `/saude` responde a sondas (Kubernetes, monitoramento) e, só para o
//!   próprio computador, quantas sessões estão em andamento (o atualizador
//!   espera elas acabarem).

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use crate::atualizacao::{self, UpdateMode};
use crate::{BoxStream, State, gestao, now_secs};

const INDEX: &str = include_str!("painel/index.html");
const APP_JS: &str = include_str!("painel/app.js");
const CSS: &str = include_str!("painel/estilo.css");
const ICON: &str = include_str!("../../../packaging/icons/elo.svg");
/// Fontes do design system da Stringari (subconjunto latino, OFL).
const FONT_SANS: &[u8] = include_bytes!("painel/montserrat.woff2");
const FONT_MONO: &[u8] = include_bytes!("painel/source-code-pro.woff2");

const COOKIE: &str = "elo_painel";
/// Validade da sessão no painel.
const SESSION_SECS: u64 = 8 * 3600;
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 16 * 1024;
/// Sessões abertas ao mesmo tempo (as vencidas saem antes).
const MAX_SESSIONS: usize = 256;

/// Sessão aberta no painel.
pub(crate) struct PanelSession {
    user: String,
    expires: u64,
}

/// O começo da conexão é um pedido do painel (e não o WebSocket dos apps)?
pub(crate) fn is_http(b: &[u8]) -> bool {
    let first = &b[..b.windows(2).position(|w| w == b"\r\n").unwrap_or(b.len())];
    let routes: [&[u8]; 5] = [b"GET /painel", b"POST /painel", b"HEAD /painel", b"GET /saude", b"HEAD /saude"];
    if routes.iter().any(|r| first.starts_with(r)) {
        return true;
    }
    // A raiz aberta no navegador (sem pedido de WebSocket) leva ao painel.
    if first.starts_with(b"GET / ") {
        let complete = b.windows(4).any(|w| w == b"\r\n\r\n");
        let lower = b.to_ascii_lowercase();
        return complete && !lower.windows(8).any(|w| w == b"upgrade:");
    }
    false
}

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    fn cookie(&self, name: &str) -> Option<&str> {
        self.header("cookie")?.split(';').filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v)
    }
}

async fn read_request(s: &mut BufReader<BoxStream>) -> Option<Request> {
    let mut head = Vec::new();
    loop {
        let before = head.len();
        let n = s.read_until(b'\n', &mut head).await.ok()?;
        if n == 0 || head.len() > MAX_HEAD {
            return None;
        }
        let line = &head[before..];
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.lines();
    let mut first = lines.next()?.split_whitespace();
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let headers: HashMap<String, String> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > MAX_BODY {
        return None;
    }
    let mut body = vec![0u8; len];
    s.read_exact(&mut body).await.ok()?;
    let path = target.split('?').next().unwrap_or("/").to_string();
    Some(Request { method, path, headers, body })
}

struct Response {
    status: u16,
    ctype: &'static str,
    body: Vec<u8>,
    headers: Vec<(&'static str, String)>,
}

impl Response {
    fn new(status: u16, ctype: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response { status, ctype, body: body.into(), headers: Vec::new() }
    }

    fn json(status: u16, v: &serde_json::Value) -> Response {
        Response::new(status, "application/json; charset=utf-8", v.to_string())
    }

    fn error(status: u16, msg: &str) -> Response {
        Response::json(status, &serde_json::json!({ "erro": msg }))
    }

    fn redirect(to: &str) -> Response {
        let mut r = Response::new(302, "text/plain; charset=utf-8", "");
        r.headers.push(("Location", to.to_string()));
        r
    }

    async fn send(self, s: &mut BufReader<BoxStream>, head_only: bool) {
        let reason = match self.status {
            200 => "OK",
            302 => "Found",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            429 => "Too Many Requests",
            _ => "Error",
        };
        let mut out = format!(
            "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; font-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n",
            self.status,
            self.ctype,
            self.body.len()
        );
        for (k, v) in &self.headers {
            out.push_str(&format!("{k}: {v}\r\n"));
        }
        out.push_str("\r\n");
        let s = s.get_mut();
        let _ = s.write_all(out.as_bytes()).await;
        if !head_only {
            let _ = s.write_all(&self.body).await;
        }
        let _ = s.flush().await;
        let _ = s.shutdown().await;
    }
}

/// Atende um pedido HTTP e fecha a conexão.
pub(crate) async fn serve(state: Arc<State>, mut s: BufReader<BoxStream>, peer: SocketAddr, tls: bool) {
    let Ok(Some(req)) = tokio::time::timeout(Duration::from_secs(15), read_request(&mut s)).await else { return };
    // Atrás de proxy confiável, o IP e o https vêm dos cabeçalhos.
    let trusted = state.trusted(peer.ip());
    let fwd_ip = req.header("cf-connecting-ip").or(req.header("x-forwarded-for")).and_then(|v| v.split(',').next()?.trim().parse::<IpAddr>().ok());
    let proxied = trusted && (fwd_ip.is_some() || req.header("x-forwarded-proto").is_some() || req.header("cf-visitor").is_some());
    let ip = if trusted { fwd_ip.unwrap_or(peer.ip()) } else { peer.ip() };
    let secure = tls || (trusted && (req.header("x-forwarded-proto") == Some("https") || req.header("cf-visitor").is_some_and(|v| v.contains("https"))));
    // O próprio computador, sem proxy no meio (o atualizador).
    let local = !proxied && !tls && peer.ip().is_loopback();
    let head_only = req.method == "HEAD";
    let resp = route(&state, &req, ip, secure, local).await;
    resp.send(&mut s, head_only).await;
}

async fn route(state: &Arc<State>, req: &Request, ip: IpAddr, secure: bool, local: bool) -> Response {
    let get = req.method == "GET" || req.method == "HEAD";
    match (get, req.path.as_str()) {
        (true, "/saude") => {
            let mut v = serde_json::json!({ "ok": true, "versao": atualizacao::CURRENT });
            if local {
                v["sessoes_ativas"] = state.active.lock().await.len().into();
            }
            return Response::json(200, &v);
        }
        (true, "/" | "/painel") => return Response::redirect("/painel/"),
        (true, "/painel/") => return Response::new(200, "text/html; charset=utf-8", INDEX),
        (true, "/painel/app.js") => return Response::new(200, "text/javascript; charset=utf-8", APP_JS),
        (true, "/painel/estilo.css") => return Response::new(200, "text/css; charset=utf-8", CSS),
        (true, "/painel/elo.svg" | "/favicon.ico") => return Response::new(200, "image/svg+xml", ICON),
        (true, "/painel/montserrat.woff2") => return Response::new(200, "font/woff2", FONT_SANS),
        (true, "/painel/source-code-pro.woff2") => return Response::new(200, "font/woff2", FONT_MONO),
        _ => {}
    }
    if !req.path.starts_with("/painel/api/") {
        return Response::error(404, "página não encontrada");
    }
    if !get {
        // Outro site não consegue mandar este cabeçalho (sem CORS, o navegador barra).
        if req.method != "POST" || req.header("x-elo-painel") != Some("1") {
            return Response::error(403, "pedido recusado");
        }
    }
    if req.path == "/painel/api/entrar" && !get {
        return login(state, req, ip, secure).await;
    }
    let token = req.cookie(COOKIE).unwrap_or_default();
    let Some(user) = session_user(state, token).await else {
        return Response::error(401, "entre com um usuário administrador");
    };
    match (get, req.path.as_str()) {
        (true, "/painel/api/estado") => Response::json(200, &snapshot(state, &user).await),
        (false, "/painel/api/sair") => {
            state.panel.lock().unwrap_or_else(|e| e.into_inner()).remove(&gestao::token_hash(token));
            let mut r = Response::json(200, &serde_json::json!({ "ok": true }));
            r.headers.push(("Set-Cookie", format!("{COOKIE}=; Path=/painel; HttpOnly; SameSite=Strict; Max-Age=0{}", if secure { "; Secure" } else { "" })));
            r
        }
        (false, "/painel/api/verificar") => {
            if !state.info.update.checks() {
                return Response::error(400, &not_checked(state.info.update));
            }
            let s = tokio::task::spawn_blocking(atualizacao::check).await.unwrap_or_default();
            *state.update.lock().unwrap_or_else(|e| e.into_inner()) = s.clone();
            Response::json(200, &serde_json::to_value(s).unwrap_or_default())
        }
        (false, "/painel/api/atualizar") => update_now(state, &user, ip).await,
        _ => Response::error(404, "ação desconhecida"),
    }
}

fn not_checked(mode: UpdateMode) -> String {
    match mode {
        UpdateMode::App => "este servidor roda dentro do app Elo, que se atualiza sozinho e traz o servidor junto".into(),
        _ => "a verificação de atualizações está desligada neste servidor (--atualizacao)".into(),
    }
}

async fn login(state: &Arc<State>, req: &Request, ip: IpAddr, secure: bool) -> Response {
    #[derive(serde::Deserialize)]
    struct Login {
        usuario: String,
        senha: String,
    }
    let Ok(l) = serde_json::from_slice::<Login>(&req.body) else { return Response::error(400, "pedido inválido") };
    if !state.limits.lock().await.allow(&format!("painel:{ip}"), 10) {
        return Response::error(429, "muitas tentativas de entrar; aguarde um minuto");
    }
    let user = gestao::norm_user(&l.usuario);
    // A mesma conta pelo app ou pelo painel: os limites somam.
    if !state.limits.lock().await.allow_in(&format!("login-usuario:{user}"), 10, Duration::from_secs(900)) {
        return Response::error(429, "muitas tentativas para esse usuário; aguarde 15 minutos");
    }
    let hash = state.gestao.lock().await.tech(&user).filter(|t| t.admin).map(|t| t.hash.clone());
    let pw = l.senha;
    // Sem o usuário (ou sem ser administrador), gasta o mesmo tempo.
    let ok = tokio::task::spawn_blocking(move || match hash {
        Some(h) => gestao::verify_password(&h, &pw),
        None => {
            let _ = gestao::hash_password(&pw);
            false
        }
    })
    .await
    .unwrap_or(false);
    if !ok {
        state.log_org(serde_json::json!({ "evento": "painel_recusado", "usuario": user, "ip": ip.to_string() })).await;
        return Response::error(401, "usuário ou senha incorretos, ou a conta não é de administrador");
    }
    let token = gestao::random_text(32);
    {
        let now = now_secs();
        let mut p = state.panel.lock().unwrap_or_else(|e| e.into_inner());
        p.retain(|_, s| s.expires > now);
        if p.len() >= MAX_SESSIONS
            && let Some(old) = p.iter().min_by_key(|(_, s)| s.expires).map(|(k, _)| k.clone())
        {
            p.remove(&old);
        }
        p.insert(gestao::token_hash(&token), PanelSession { user: user.clone(), expires: now + SESSION_SECS });
    }
    state.log_org(serde_json::json!({ "evento": "painel_entrada", "usuario": user, "ip": ip.to_string() })).await;
    eprintln!("[painel] {user} entrou de {ip}");
    let mut r = Response::json(200, &serde_json::json!({ "ok": true }));
    r.headers.push(("Set-Cookie", format!("{COOKIE}={token}; Path=/painel; HttpOnly; SameSite=Strict; Max-Age={SESSION_SECS}{}", if secure { "; Secure" } else { "" })));
    r
}

/// Usuário da sessão, se ela vale e a conta ainda é de administrador.
async fn session_user(state: &State, token: &str) -> Option<String> {
    if token.is_empty() {
        return None;
    }
    let h = gestao::token_hash(token);
    let user = {
        let p = state.panel.lock().unwrap_or_else(|e| e.into_inner());
        let s = p.get(&h)?;
        (s.expires > now_secs()).then(|| s.user.clone())?
    };
    if state.gestao.lock().await.tech(&user).is_some_and(|t| t.admin) {
        Some(user)
    } else {
        state.panel.lock().unwrap_or_else(|e| e.into_inner()).remove(&h);
        None
    }
}

async fn update_now(state: &Arc<State>, user: &str, ip: IpAddr) -> Response {
    let available = state.update.lock().unwrap_or_else(|e| e.into_inner()).disponivel.clone();
    let Some(version) = available else { return Response::error(400, "não há versão nova (clique em Verificar agora)") };
    let msg = match state.info.update {
        UpdateMode::Systemd => {
            let p = state.data.join(atualizacao::REQUEST_FILE);
            if let Err(e) = std::fs::write(&p, version.as_bytes()) {
                return Response::error(400, &format!("não foi possível pedir a atualização ({}: {e})", p.display()));
            }
            "Pedido enviado: o serviço elo-server-atualizar instala a versão nova em instantes e reinicia o servidor."
        }
        UpdateMode::Restart => {
            crate::restart_for_update(state.clone(), version.clone());
            "O servidor vai reiniciar agora; o orquestrador sobe a imagem nova."
        }
        UpdateMode::Notify => return Response::error(400, "este servidor só avisa: atualize o pacote ou a imagem (docker pull) e reinicie"),
        UpdateMode::App | UpdateMode::Off => return Response::error(400, &not_checked(state.info.update)),
    };
    state.log_org(serde_json::json!({ "evento": "painel_atualizar", "usuario": user, "versao": version, "ip": ip.to_string() })).await;
    Response::json(200, &serde_json::json!({ "mensagem": msg }))
}

/// Tudo o que o painel mostra.
async fn snapshot(state: &State, user: &str) -> serde_json::Value {
    use serde_json::json;
    let known = state.known.lock().await.clone();
    let name = |id: &str| known.get(id).map(|k| k.name.clone()).unwrap_or_default();
    let mut online: Vec<serde_json::Value> = state
        .online
        .lock()
        .await
        .iter()
        .filter_map(|(id, v)| v.last().map(|d| json!({ "id": id, "nome": d.name, "sistema": d.os, "ip": d.ip, "desde": d.since })))
        .collect();
    online.sort_by_key(|d| d["nome"].as_str().unwrap_or_default().to_lowercase());
    let mut active: Vec<(String, String, u64)> = state.active.lock().await.values().cloned().collect();
    active.sort_by_key(|a| std::cmp::Reverse(a.2));
    let active: Vec<serde_json::Value> = active.iter().map(|(h, v, start)| json!({ "anfitriao": h, "nome_anfitriao": name(h), "visualizador": v, "nome_visualizador": name(v), "inicio": start })).collect();
    let techs_online: Vec<String> = state.techs_online.lock().await.iter().map(|t| t.user.clone()).collect();
    let (org, techs, counts) = {
        let g = state.gestao.lock().await;
        let mut techs: Vec<serde_json::Value> = g
            .techs
            .iter()
            .map(|t| json!({ "usuario": t.user, "nome": t.name, "admin": t.admin, "online": techs_online.contains(&t.user), "desde": t.since, "sso": !t.sso_sub.is_empty() }))
            .collect();
        techs.sort_by_key(|t| (!t["online"].as_bool().unwrap_or(false), t["nome"].as_str().unwrap_or_default().to_lowercase()));
        let org = json!({
            "nome": g.org.name,
            "fechada": g.org.private,
            "sso": g.org.sso.enabled().then(|| g.org.sso.label.clone()),
            "pedidos": g.requests.len(),
        });
        let counts = (g.companies.len(), g.devices.len());
        (org, techs, counts)
    };
    let data = state.data.clone();
    let recent = tokio::task::spawn_blocking(move || {
        let text = std::fs::read_to_string(data.join("sessoes.jsonl")).unwrap_or_default();
        text.lines().rev().take(50).filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let recent: Vec<serde_json::Value> = recent
        .iter()
        .map(|v| {
            let h = v["anfitriao"].as_str().unwrap_or_default();
            json!({
                "anfitriao": h,
                "nome_anfitriao": name(h),
                "visualizador": v["visualizador"],
                "nome_visualizador": v.get("nome_visualizador").cloned().unwrap_or_else(|| name(v["visualizador"].as_str().unwrap_or_default()).into()),
                "tecnico": v.get("tecnico_nome").cloned().unwrap_or_default(),
                "inicio": v["inicio"],
                "fim": v["fim"],
                "bytes": v["bytes"],
            })
        })
        .collect();
    let update = state.update.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let info = &state.info;
    let last_install = atualizacao::read_outcome(&state.data);
    json!({
        "usuario": user,
        "agora": now_secs(),
        "servidor": {
            "versao": elo_proto::build::describe(atualizacao::CURRENT),
            "codigo_fonte": elo_proto::build::source_url(),
            "endereco": info.listen,
            "tls": info.tls,
            "impressao": info.fingerprint,
            "iniciado": info.started,
            "retencao_dias": state.retention_days.load(std::sync::atomic::Ordering::Relaxed),
            "dispositivos_conhecidos": known.len(),
            "empresas": counts.0,
            "computadores_empresas": counts.1,
            "primeiro_acesso": state.setup.lock().await.is_some(),
        },
        "organizacao": org,
        "atualizacao": {
            "modo": info.update.key(),
            "atual": atualizacao::CURRENT,
            "disponivel": update.disponivel,
            "verificado": update.verificado,
            "erro": update.erro,
            "timer": info.update == UpdateMode::Systemd && atualizacao::timer_enabled(),
            "ultima": last_install,
        },
        "online": online,
        "ativas": active,
        "recentes": recent,
        "tecnicos": techs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_requests_are_told_apart_from_websocket() {
        assert!(is_http(b"GET /painel/ HTTP/1.1\r\nHost: x\r\n\r\n"));
        assert!(is_http(b"POST /painel/api/entrar HTTP/1.1\r\n"));
        assert!(is_http(b"GET /saude HTTP/1.1\r\n\r\n"));
        assert!(is_http(b"GET / HTTP/1.1\r\nHost: x\r\nAccept: text/html\r\n\r\n"));
        // WebSocket dos apps (e pedido ainda incompleto): segue para o WebSocket.
        assert!(!is_http(b"GET / HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n"));
        assert!(!is_http(b"GET / HTTP/1.1\r\nHost: x\r\n"));
        assert!(!is_http(b"GET /outra HTTP/1.1\r\n\r\n"));
    }
}
