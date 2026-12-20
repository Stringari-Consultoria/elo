// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Login pela conta da organização no navegador (OAuth 2.0 + OpenID
//! Connect, como pede a RFC 8252 para apps instalados):
//!
//! - código de autorização com PKCE (S256) e `state` contra outro site
//!   jogando um código no retorno;
//! - retorno em `http://127.0.0.1:<porta>/`, uma porta qualquer só deste
//!   computador, aberta só durante o login;
//! - o `nonce` vem do servidor do Elo, que confere o token de identidade
//!   (o app só o repassa; a senha da pessoa fica com o provedor).
//!
//! Bloqueia até a pessoa terminar no navegador: rode numa thread.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use elo_proto::ctrl::SsoStart;
use rand::Rng;
use sha2::{Digest, Sha256};

/// Tempo para a pessoa entrar no navegador.
const WAIT: Duration = Duration::from_secs(300);

/// Abre o login no navegador e devolve o token de identidade.
pub fn run(s: &SsoStart) -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("não foi possível esperar o retorno do login: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/");
    let verifier = random(64);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random(32);
    let url = authorize_url(s, &redirect, &state, &challenge);
    crate::ui::open_url(&url);
    let code = wait_code(&listener, &state)?;
    exchange(s, &code, &redirect, &verifier)
}

/// Endereço do login no provedor.
pub fn authorize_url(s: &SsoStart, redirect: &str, state: &str, challenge: &str) -> String {
    let sep = if s.authorize.contains('?') { '&' } else { '?' };
    format!(
        "{}{sep}response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&nonce={}&code_challenge={}&code_challenge_method=S256&prompt=select_account",
        s.authorize,
        enc(&s.client_id),
        enc(redirect),
        enc("openid email profile"),
        enc(state),
        enc(&s.nonce),
        enc(challenge)
    )
}

fn random(n: usize) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    let mut r = rand::thread_rng();
    (0..n).map(|_| A[r.gen_range(0..A.len())] as char).collect()
}

/// Codificação de URL (só os caracteres livres passam).
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16) {
                Ok(v) => {
                    out.push(v);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Valor de um parâmetro da query.
fn param(query: &str, key: &str) -> Option<String> {
    query.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| dec(v))
}

fn page(ok: bool, text: &str) -> String {
    let esc = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (title, color) = if ok { ("Pronto", "#1a7f37") } else { ("Não deu certo", "#b42318") };
    format!(
        "<!doctype html><meta charset=utf-8><title>Elo</title><body style=\"font-family:system-ui,sans-serif;max-width:32em;margin:15vh auto;padding:0 1em\"><h1 style=\"color:{color}\">{title}</h1><p>{esc}</p></body>"
    )
}

fn reply(s: &mut std::net::TcpStream, status: &str, body: &str) {
    let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len());
}

/// Espera o navegador voltar com o código (ou com o erro do provedor).
fn wait_code(listener: &TcpListener, state: &str) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        let mut s = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        let _ = BufReader::new(&s).read_line(&mut line);
        let target = line.split_whitespace().nth(1).unwrap_or("");
        let Some(query) = target.strip_prefix("/?") else {
            // Favicon e afins.
            reply(&mut s, "404 Not Found", "");
            continue;
        };
        if param(query, "state").as_deref() != Some(state) {
            // Não é o retorno deste login (outra aba, outro site): ignora.
            reply(&mut s, "400 Bad Request", &page(false, "Este retorno não é do login que o Elo abriu. Volte ao Elo e tente de novo."));
            continue;
        }
        if let Some(e) = param(query, "error") {
            let d = param(query, "error_description").unwrap_or_default();
            reply(&mut s, "200 OK", &page(false, "O login foi cancelado ou recusado. Volte ao Elo."));
            return Err(format!("o provedor de login recusou: {e} {d}").trim().to_string());
        }
        let Some(code) = param(query, "code").filter(|c| !c.is_empty()) else {
            reply(&mut s, "400 Bad Request", &page(false, "O provedor não mandou o código. Volte ao Elo e tente de novo."));
            continue;
        };
        reply(&mut s, "200 OK", &page(true, "Login feito. Pode fechar esta aba e voltar ao Elo."));
        return Ok(code);
    }
    Err("o login no navegador não terminou em 5 minutos".into())
}

/// Troca o código pelo token de identidade (com o verificador do PKCE).
fn exchange(s: &SsoStart, code: &str, redirect: &str, verifier: &str) -> Result<String, String> {
    if !s.token.starts_with("https://") && !s.token.starts_with("http://127.0.0.1:") && !s.token.starts_with("http://localhost:") {
        return Err(format!("endereço do provedor sem HTTPS: {}", s.token));
    }
    let mut form = vec![("grant_type", "authorization_code"), ("code", code), ("redirect_uri", redirect), ("client_id", s.client_id.as_str()), ("code_verifier", verifier)];
    if !s.client_secret.is_empty() {
        form.push(("client_secret", s.client_secret.as_str()));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).build().into();
    let mut r = agent.post(&s.token).header("Accept", "application/json").send_form(form).map_err(|e| format!("provedor de login: {e}"))?;
    let status = r.status().as_u16();
    let text = r.body_mut().with_config().limit(1 << 20).read_to_string().map_err(|e| format!("provedor de login: {e}"))?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| format!("resposta inesperada do provedor de login (HTTP {status})"))?;
    if let Some(t) = v["id_token"].as_str() {
        return Ok(t.to_string());
    }
    let e = v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("sem token de identidade (confira se o escopo \"openid\" está liberado)");
    Err(format!("provedor de login (HTTP {status}): {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_and_query() {
        let s = SsoStart { authorize: "https://login.exemplo.com/auth".into(), client_id: "id 1".into(), nonce: "n".into(), ..Default::default() };
        let u = authorize_url(&s, "http://127.0.0.1:5000/", "st", "ch");
        assert!(u.starts_with("https://login.exemplo.com/auth?response_type=code&client_id=id%201&redirect_uri=http%3A%2F%2F127.0.0.1%3A5000%2F&scope=openid%20email%20profile"), "{u}");
        assert!(u.contains("&code_challenge=ch&code_challenge_method=S256"));
        let s = SsoStart { authorize: "https://x/auth?tenant=1".into(), ..s };
        assert!(authorize_url(&s, "r", "s", "c").starts_with("https://x/auth?tenant=1&response_type=code"));
        assert_eq!(param("code=a%2Fb+c&state=xyz", "code").as_deref(), Some("a/b c"));
        assert_eq!(param("code=1&state=xyz", "state").as_deref(), Some("xyz"));
        assert_eq!(dec("100%"), "100%");
        assert_eq!(dec("%4"), "%4");
    }

    /// O navegador volta com o código no endereço local.
    #[test]
    fn receives_the_code() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || wait_code(&l, "st-1"));
        let get = |path: &str| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut r = String::new();
            let _ = std::io::Read::read_to_string(&mut s, &mut r);
            r
        };
        assert!(get("/favicon.ico").starts_with("HTTP/1.1 404"));
        assert!(get("/?code=roubado&state=outro").starts_with("HTTP/1.1 400"), "state errado não vale");
        assert!(get("/?code=c%2B1&state=st-1").contains("Login feito"));
        assert_eq!(t.join().unwrap().unwrap(), "c+1");
    }
}
