// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Login pela conta da organização (OpenID Connect).
//!
//! O app abre o login do provedor no navegador (código + PKCE, retorno em
//! 127.0.0.1) e manda ao servidor o token de identidade. Aqui o servidor
//! confere tudo antes de acreditar nele:
//!
//! - assinatura (RS256 ou ES256) com as chaves publicadas pelo provedor
//!   (`jwks_uri` da descoberta); `none` e HMAC são recusados;
//! - emissor igual ao configurado, o cliente na audiência, validade e o
//!   `nonce` que o próprio servidor entregou a esta conexão (uso único);
//! - e-mail não marcado como "não verificado" e de um domínio aceito.
//!
//! As consultas ao provedor bloqueiam: chame fora do tokio (`spawn_blocking`).

use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;

/// Endereços e chaves do provedor (da descoberta).
#[derive(Debug, Clone)]
pub struct Provider {
    pub issuer: String,
    pub authorize: String,
    pub token: String,
    jwks_uri: String,
    keys: Vec<Jwk>,
    fetched: Instant,
}

#[derive(Debug, Clone, Deserialize)]
struct Jwk {
    #[serde(default)]
    kty: String,
    #[serde(default)]
    kid: String,
    #[serde(default)]
    n: String,
    #[serde(default)]
    e: String,
    #[serde(default)]
    crv: String,
    #[serde(default)]
    x: String,
    #[serde(default)]
    y: String,
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
}

/// Quem o provedor diz que é.
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    /// Identificador estável da pessoa no provedor.
    pub sub: String,
    pub email: String,
    pub name: String,
}

/// Endereço aceitável para falar com o provedor: HTTPS, ou HTTP só no
/// próprio computador (testes e provedores locais).
fn safe_url(u: &str) -> bool {
    let u = u.trim();
    u.starts_with("https://") || u.starts_with("http://127.0.0.1:") || u.starts_with("http://localhost:")
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(true).build().into()
}

fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    if !safe_url(url) {
        return Err(format!("endereço do provedor sem HTTPS: {url}"));
    }
    let mut r = agent().get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let text = r.body_mut().with_config().limit(1 << 20).read_to_string().map_err(|e| format!("{url}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{url}: {e}"))
}

/// Descoberta (`/.well-known/openid-configuration`) e as chaves do provedor.
pub fn discover(issuer: &str) -> Result<Provider, String> {
    let issuer = issuer.trim().trim_end_matches('/');
    let d: Discovery = get_json(&format!("{issuer}/.well-known/openid-configuration"))?;
    if d.issuer.trim_end_matches('/') != issuer {
        return Err(format!("o provedor se apresenta como {} e não como {issuer}", d.issuer));
    }
    for u in [&d.authorization_endpoint, &d.token_endpoint, &d.jwks_uri] {
        if !safe_url(u) {
            return Err(format!("endereço do provedor sem HTTPS: {u}"));
        }
    }
    let keys = get_json::<Jwks>(&d.jwks_uri)?.keys;
    Ok(Provider { issuer: d.issuer, authorize: d.authorization_endpoint, token: d.token_endpoint, jwks_uri: d.jwks_uri, keys, fetched: Instant::now() })
}

impl Provider {
    /// Descoberta com mais de uma hora: busque de novo.
    pub fn stale(&self) -> bool {
        self.fetched.elapsed() > Duration::from_secs(3600)
    }

    /// O provedor trocou as chaves (chave nova no token): busca de novo, no
    /// máximo a cada minuto.
    pub fn refresh_keys(&mut self) -> Result<(), String> {
        if self.fetched.elapsed() < Duration::from_secs(60) {
            return Ok(());
        }
        self.keys = get_json::<Jwks>(&self.jwks_uri)?.keys;
        self.fetched = Instant::now();
        Ok(())
    }

    pub fn has_key(&self, kid: &str) -> bool {
        self.keys.iter().any(|k| k.kid == kid)
    }
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    #[serde(default)]
    kid: String,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: Audience,
    #[serde(default)]
    azp: Option<String>,
    exp: u64,
    #[serde(default)]
    iat: u64,
    #[serde(default)]
    nonce: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    email_verified: Option<serde_json::Value>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    preferred_username: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

impl Audience {
    fn has(&self, id: &str) -> bool {
        match self {
            Audience::One(a) => a == id,
            Audience::Many(v) => v.iter().any(|a| a == id),
        }
    }

    fn len(&self) -> usize {
        match self {
            Audience::One(_) => 1,
            Audience::Many(v) => v.len(),
        }
    }
}

/// `kid` do cabeçalho (para saber se precisa buscar chaves novas).
pub fn key_id(token: &str) -> Option<String> {
    let h = token.split('.').next()?;
    serde_json::from_slice::<Header>(&URL_SAFE_NO_PAD.decode(h).ok()?).ok().map(|h| h.kid)
}

/// Confere o token de identidade e devolve quem ele diz que é.
pub fn verify(token: &str, p: &Provider, client_id: &str, nonce: &str, domains: &[String], now: u64) -> Result<Identity, String> {
    let bad = |m: &str| Err(format!("token de identidade recusado: {m}"));
    let parts: Vec<&str> = token.trim().split('.').collect();
    if parts.len() != 3 || token.len() > 16 * 1024 {
        return bad("formato inválido");
    }
    let dec = |s: &str| URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).map_err(|_| "base64 inválido".to_string());
    let header: Header = serde_json::from_slice(&dec(parts[0])?).map_err(|_| "cabeçalho inválido".to_string())?;
    let signed = format!("{}.{}", parts[0], parts[1]);
    let sig = dec(parts[2])?;
    // Com `kid`, só a chave dele; sem `kid`, qualquer chave do tipo certo.
    let keys = p.keys.iter().filter(|k| header.kid.is_empty() || k.kid == header.kid);
    let ok = match header.alg.as_str() {
        "RS256" => keys.filter(|k| k.kty == "RSA").any(|k| {
            let (Ok(n), Ok(e)) = (dec(&k.n), dec(&k.e)) else { return false };
            ring::signature::RsaPublicKeyComponents { n: &n, e: &e }.verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &sig).is_ok()
        }),
        "ES256" => keys.filter(|k| k.kty == "EC" && k.crv == "P-256").any(|k| {
            let (Ok(x), Ok(y)) = (dec(&k.x), dec(&k.y)) else { return false };
            if x.len() != 32 || y.len() != 32 {
                return false;
            }
            let mut point = vec![4u8];
            point.extend(x);
            point.extend(y);
            ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, point).verify(signed.as_bytes(), &sig).is_ok()
        }),
        other => return bad(&format!("algoritmo {other} não aceito")),
    };
    if !ok {
        return bad("assinatura não confere com as chaves do provedor");
    }
    let c: Claims = serde_json::from_slice(&dec(parts[1])?).map_err(|_| "conteúdo inválido".to_string())?;
    if c.iss.trim_end_matches('/') != p.issuer.trim_end_matches('/') {
        return bad("emitido por outro provedor");
    }
    if !c.aud.has(client_id) || (c.aud.len() > 1 && c.azp.as_deref() != Some(client_id)) {
        return bad("emitido para outro aplicativo");
    }
    // Um minuto de folga para relógios um pouco fora.
    if c.exp + 60 < now || c.iat > now + 300 {
        return bad("vencido (confira o relógio deste computador e o do servidor)");
    }
    if nonce.is_empty() || c.nonce != nonce {
        return bad("não foi pedido nesta conexão (abra o login de novo)");
    }
    let verified = match &c.email_verified {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => s == "true",
        _ => true,
    };
    let email = c.email.clone().or(c.preferred_username.clone()).unwrap_or_default().trim().to_lowercase();
    if email.is_empty() || !email.contains('@') {
        return bad("o provedor não informou o e-mail (inclua o escopo \"email\")");
    }
    if !verified {
        return bad("o provedor diz que esse e-mail não foi verificado");
    }
    if !domain_ok(&email, domains) {
        return bad(&format!("o e-mail {email} não é de um domínio aceito pela organização"));
    }
    if c.sub.is_empty() {
        return bad("sem identificador da pessoa");
    }
    let name = c.name.unwrap_or_default();
    Ok(Identity { sub: c.sub, name: elo_proto::plain_text(if name.trim().is_empty() { &email } else { &name }, 80), email })
}

/// E-mail de um dos domínios (vazio = qualquer domínio).
pub fn domain_ok(email: &str, domains: &[String]) -> bool {
    let d = email.rsplit_once('@').map(|x| x.1.to_lowercase()).unwrap_or_default();
    domains.iter().all(|x| x.trim().is_empty()) || domains.iter().any(|x| x.trim().trim_start_matches('@').eq_ignore_ascii_case(&d))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

    /// Provedor de teste com uma chave P-256.
    pub fn test_provider() -> (Provider, EcdsaKeyPair) {
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let pt = kp.public_key().as_ref();
        let jwk = Jwk { kty: "EC".into(), kid: "k1".into(), n: String::new(), e: String::new(), crv: "P-256".into(), x: URL_SAFE_NO_PAD.encode(&pt[1..33]), y: URL_SAFE_NO_PAD.encode(&pt[33..65]) };
        (Provider { issuer: "https://login.exemplo.com".into(), authorize: String::new(), token: String::new(), jwks_uri: String::new(), keys: vec![jwk], fetched: Instant::now() }, kp)
    }

    pub fn sign(kp: &EcdsaKeyPair, kid: &str, claims: serde_json::Value) -> String {
        let h = URL_SAFE_NO_PAD.encode(serde_json::json!({"alg": "ES256", "kid": kid}).to_string());
        let c = URL_SAFE_NO_PAD.encode(claims.to_string());
        let msg = format!("{h}.{c}");
        let sig = kp.sign(&ring::rand::SystemRandom::new(), msg.as_bytes()).unwrap();
        format!("{msg}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref()))
    }

    fn claims(now: u64) -> serde_json::Value {
        serde_json::json!({"iss": "https://login.exemplo.com", "sub": "123", "aud": "elo-app", "exp": now + 600, "iat": now, "nonce": "n1", "email": "Bia@Empresa.com.br", "email_verified": true, "name": "Bia Lima"})
    }

    #[test]
    fn accepts_a_good_token() {
        let (p, kp) = test_provider();
        let now = 1_800_000_000;
        let id = verify(&sign(&kp, "k1", claims(now)), &p, "elo-app", "n1", &["empresa.com.br".into()], now).unwrap();
        assert_eq!(id, Identity { sub: "123".into(), email: "bia@empresa.com.br".into(), name: "Bia Lima".into() });
    }

    #[test]
    fn refuses_bad_tokens() {
        let (p, kp) = test_provider();
        let (other, okp) = test_provider();
        let _ = other;
        let now = 1_800_000_000;
        let none: &[String] = &[];
        let with = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut c = claims(now);
            f(&mut c);
            sign(&kp, "k1", c)
        };
        let cases: Vec<(String, &str, &str)> = vec![
            (sign(&okp, "k1", claims(now)), "n1", "assinatura"),
            (with(&|c| c["iss"] = "https://outro.com".into()), "n1", "outro provedor"),
            (with(&|c| c["aud"] = "outro-app".into()), "n1", "outro aplicativo"),
            (with(&|c| c["aud"] = serde_json::json!(["elo-app", "outro"])), "n1", "outro aplicativo"),
            (with(&|c| c["exp"] = (now - 120).into()), "n1", "vencido"),
            (sign(&kp, "k1", claims(now)), "n2", "nesta conexão"),
            (sign(&kp, "k1", claims(now)), "", "nesta conexão"),
            (with(&|c| c["email_verified"] = false.into()), "n1", "verificado"),
            (with(&|c| c["email_verified"] = "false".into()), "n1", "verificado"),
            (with(&|c| c.as_object_mut().map(|o| o.remove("email")).map(|_| ()).unwrap_or(())), "n1", "e-mail"),
        ];
        for (t, nonce, why) in cases {
            let e = verify(&t, &p, "elo-app", nonce, none, now).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
        // Domínio fora da lista.
        let e = verify(&sign(&kp, "k1", claims(now)), &p, "elo-app", "n1", &["outra.com".into()], now).unwrap_err();
        assert!(e.contains("domínio"), "{e}");
        // Sem assinatura ("none") e conteúdo trocado depois de assinado.
        let good = sign(&kp, "k1", claims(now));
        let mut parts: Vec<String> = good.split('.').map(str::to_string).collect();
        let none_h = URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#);
        assert!(verify(&format!("{none_h}.{}.", parts[1]), &p, "elo-app", "n1", none, now).unwrap_err().contains("algoritmo"));
        let mut c = claims(now);
        c["email"] = "chefe@empresa.com.br".into();
        parts[1] = URL_SAFE_NO_PAD.encode(c.to_string());
        assert!(verify(&parts.join("."), &p, "elo-app", "n1", none, now).unwrap_err().contains("assinatura"));
    }

    /// RS256 (Google, Microsoft): chave e token gerados com o openssl.
    #[test]
    fn accepts_rs256() {
        let p = Provider { issuer: "https://login.exemplo.com".into(), authorize: String::new(), token: String::new(), jwks_uri: String::new(), keys: vec![Jwk { kty: "RSA".into(), kid: "r1".into(), n: RSA_N.into(), e: "AQAB".into(), crv: String::new(), x: String::new(), y: String::new() }], fetched: Instant::now() };
        let id = verify(RSA_TOKEN, &p, "elo-app", "n1", &[], 1_800_000_000).unwrap();
        assert_eq!(id.email, "bia@empresa.com.br");
        let tampered = RSA_TOKEN.replacen('.', ".x", 1);
        assert!(verify(&tampered, &p, "elo-app", "n1", &[], 1_800_000_000).is_err());
    }

    #[test]
    fn domains() {
        assert!(domain_ok("a@x.com", &[]));
        assert!(domain_ok("a@X.com", &["@x.com".into()]));
        assert!(!domain_ok("a@y.com", &["x.com".into()]));
        assert!(!domain_ok("a@sub.x.com", &["x.com".into()]));
    }

    const RSA_N: &str = "q-TNecbapwd99Jpe8dTNuDkWVDRPc60oCnvDZAv-PH5Sgwr1HZzdD37lJIq1xlrpUnCSO-6DxB9w6IK9BnNC6GdbZP3KdVN0thEPLFa5RcRRvgErL4aPcwSlS-QwuWmstNDQamZQlXLXXsjwM09GdANsQlR6obrpUK9ZfS_u1fsdVs3iXOAOpsDuUtYc5rP4Ezu5faxC4qZ-L5x7h4yBiyImMD0nH3DfiiAH1oysFtptghw8kAwGtwE5pb82fWDPR97PhwM-vyLY6Hnzd0JJOOJK1YdX_TmLk3JGobX7h7CdBFr74tZwJgPoSIZh9j_dOvoudJ2U28WUr4TgQo54Hw";
    const RSA_TOKEN: &str = "eyJhbGciOiJSUzI1NiIsImtpZCI6InIxIn0.eyJpc3MiOiJodHRwczovL2xvZ2luLmV4ZW1wbG8uY29tIiwic3ViIjoici0xMjMiLCJhdWQiOiJlbG8tYXBwIiwiZXhwIjoxODAwMDAwNjAwLCJpYXQiOjE4MDAwMDAwMDAsIm5vbmNlIjoibjEiLCJlbWFpbCI6ImJpYUBlbXByZXNhLmNvbS5iciIsImVtYWlsX3ZlcmlmaWVkIjp0cnVlLCJuYW1lIjoiQmlhIn0.Lh5FPF2UTSnjwXWyE27hOG1Q_FD-d6rakkrIHMGg8ygSDtpaZtFdxUMyGa3267t5Tbnoa2U-LIXWXRsvuSOOJsNk-cu57EJNng5QbXj_mg_FUmRIzW7jjJpGNrvAkgOAxH8IMkFArD2DNG2ThNDEQQPVJ-TP1J0pxLfyDSqDRgd6FyLToSrAJRXheNuDBr-iThVa4fr-rz2gaENqaEU57gMo7GezvIu3eGUrEyqMiiwpQcWIGB8BKV5RxQVEA2tT_yP76SLXmOhszUuPVTYmTA32MjtwGmuFJWafjEZDPRliCO5gtE1ZZmrXETEb5-WCiMOvLzIzh6jtmNAZCJE9_A";
}
