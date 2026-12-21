// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Servidor do Elo (biblioteca).
//!
//! - Registra dispositivos e devolve um ID de 9 dígitos estável (guarda só o
//!   hash do segredo do dispositivo).
//! - Encaminha convites de conexão ao anfitrião.
//! - Faz o relay das sessões: depois do pareamento, só repassa bytes já
//!   cifrados ponta a ponta pelos apps (não tem a chave).
//! - Registra metadados das sessões (IDs, início, fim, volume) para operação
//!   e cobrança futura — nunca o conteúdo.
//!
//! Usado pelo binário `elo-server` e embutido no app (servidor local, que sobe
//! junto com o Elo — ver [`Background`]).
//!
//! Na mesma porta aceita o protocolo direto (TCP + TLS) e WebSocket (para ficar
//! atrás de proxies HTTP como o Cloudflare Tunnel). Sem TLS, só aceita
//! conexões vindas do próprio computador (o `cloudflared`, por exemplo) ou de
//! um proxy configurado (`--proxy-confiavel`).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use elo_proto::ctrl::{ErrorCode, FromServer, HelpRequest, Manage, Overview, ToServer};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rand::Rng;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, mpsc, oneshot};

pub mod atualizacao;
mod gestao;
mod oidc;
mod painel;

pub use atualizacao::UpdateMode;

use gestao::{CompanyRec, Gestao, JoinRec, TechRec};

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}
type BoxStream = Box<dyn Stream>;

async fn read_frame(s: &mut (impl AsyncRead + Unpin)) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    s.read_exact(&mut len).await?;
    let n = u32::from_le_bytes(len) as usize;
    if n > 64 * 1024 {
        return Err(std::io::Error::other("mensagem de controle grande demais"));
    }
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn write_msg(s: &mut (impl AsyncWrite + Unpin), m: &FromServer) -> std::io::Result<()> {
    let data = postcard::to_stdvec(m).map_err(std::io::Error::other)?;
    write_raw(s, &data).await
}

async fn write_raw(s: &mut (impl AsyncWrite + Unpin), data: &[u8]) -> std::io::Result<()> {
    s.write_all(&(data.len() as u32).to_le_bytes()).await?;
    s.write_all(data).await?;
    s.flush().await
}

struct Device {
    tx: mpsc::Sender<FromServer>,
    name: String,
    os: String,
    ip: String,
    since: u64,
}

struct Pending {
    secret: [u8; 16],
    host_id: String,
    viewer_id: String,
    created: Instant,
    /// Primeiro lado que chegou esperando o outro.
    waiting: Option<(bool, oneshot::Sender<BoxStream>)>,
    /// Técnico que pediu a conexão (vai para o histórico).
    tech: Option<String>,
}

/// Técnico logado numa conexão de controle.
struct TechConn {
    conn: u64,
    user: String,
    tx: mpsc::Sender<FromServer>,
}

#[derive(Default)]
struct Limits {
    hits: HashMap<String, Vec<Instant>>,
}

impl Limits {
    /// No máximo `n` eventos por minuto para a chave.
    fn allow(&mut self, key: &str, n: usize) -> bool {
        self.allow_in(key, n, Duration::from_secs(60))
    }

    /// No máximo `n` eventos para a chave dentro da janela.
    fn allow_in(&mut self, key: &str, n: usize, window: Duration) -> bool {
        let now = Instant::now();
        let v = self.hits.entry(key.to_string()).or_default();
        v.retain(|t| now.duration_since(*t) < window);
        if v.len() >= n {
            return false;
        }
        v.push(now);
        true
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Known {
    name: String,
    os: String,
    mac: String,
    ip: String,
    /// Visto pela última vez (segundos desde 1970).
    #[serde(default)]
    seen: u64,
}

struct State {
    data: PathBuf,
    /// hash(token) → ID
    ids: Mutex<HashMap<String, String>>,
    /// Conexões ativas por ID (a mais recente recebe os convites).
    online: Mutex<HashMap<String, Vec<Device>>>,
    pending: Mutex<HashMap<u64, Pending>>,
    limits: Mutex<Limits>,
    /// Sessões no relay agora: id → (anfitrião, visualizador, início).
    active: Mutex<HashMap<u64, (String, String, u64)>>,
    /// Último nome, sistema, MAC e IP de cada ID (`dispositivos.json`): painel
    /// e Wake-on-LAN.
    known: Mutex<HashMap<String, Known>>,
    /// Dias que o histórico de sessões é guardado (0 = para sempre).
    retention_days: std::sync::atomic::AtomicU32,
    /// Empresas, técnicos e computadores das empresas (`gestao.json`).
    gestao: Mutex<Gestao>,
    /// Código de primeiro acesso (enquanto não há técnicos).
    setup: Mutex<Option<String>>,
    /// Pedidos de ajuda abertos, por computador.
    help: Mutex<HashMap<String, HelpRequest>>,
    techs_online: Mutex<Vec<TechConn>>,
    /// Quem pediu para entrar na organização e espera a aprovação (conexão e usuário).
    waiting: Mutex<Vec<TechConn>>,
    /// Provedor do login da organização (descoberta e chaves), guardado.
    oidc: std::sync::Mutex<Option<oidc::Provider>>,
    /// Códigos de suporte na tela dos aparelhos: código → (ID, nome, validade).
    support: Mutex<HashMap<String, (String, String, u64)>>,
    /// Códigos que os técnicos passam para as pessoas digitarem no aparelho.
    tech_codes: Mutex<HashMap<String, TechCodeEntry>>,
    /// Proxies que podem falar sem TLS e informar o IP real (além do próprio computador).
    proxies: Vec<(std::net::IpAddr, u8)>,
    /// Conexões abertas por IP (limite contra quem abre milhares).
    conns: std::sync::Mutex<HashMap<std::net::IpAddr, usize>>,
    /// Envio do painel aos técnicos já agendado.
    notify_queued: std::sync::atomic::AtomicBool,
    /// Como o servidor está rodando (para o painel do navegador).
    info: ServerInfo,
    /// Última verificação de versão nova.
    update: std::sync::Mutex<atualizacao::Status>,
    /// Sessões abertas no painel do navegador: hash(cookie) → sessão.
    panel: std::sync::Mutex<HashMap<String, painel::PanelSession>>,
}

/// Como o servidor está rodando, para o painel.
struct ServerInfo {
    listen: String,
    /// "autoassinado", "certificado" ou "desligado".
    tls: &'static str,
    fingerprint: Option<String>,
    /// Início (segundos desde 1970).
    started: u64,
    update: UpdateMode,
}

/// Conexões abertas ao mesmo tempo, no total e por IP (fora os proxies).
/// Por IP é folgado: um escritório inteiro sai pelo mesmo IP.
const MAX_CONNS: usize = 8192;
const MAX_CONNS_PER_IP: usize = 512;
/// Sessão no relay sem nenhum byte por este tempo é encerrada (os apps
/// mandam algo a cada poucos segundos).
const RELAY_IDLE: Duration = Duration::from_secs(180);
/// ID sem aparecer por este tempo (e fora de empresa) é esquecido.
const ID_UNUSED_DAYS: u64 = 365;

/// Vaga de conexão; devolvida ao sair.
struct Slot {
    state: Arc<State>,
    ip: Option<std::net::IpAddr>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut c = self.state.conns.lock().unwrap_or_else(|e| e.into_inner());
        let key = self.ip.unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
        if let Some(n) = c.get_mut(&key) {
            *n -= 1;
            if *n == 0 {
                c.remove(&key);
            }
        }
    }
}

/// Trava do histórico de sessões: a limpeza não pode reescrever o arquivo
/// enquanto uma sessão nova é gravada (a linha nova se perdia).
static LOG: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn append_log(p: &Path, text: &str) {
    use std::io::Write;
    let _g = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    if let Ok(mut f) = o.open(p) {
        let _ = f.write_all(text.as_bytes());
    }
}

/// "10.0.0.5" ou "172.16.0.0/12".
fn parse_net(s: &str) -> Option<(std::net::IpAddr, u8)> {
    let (ip, bits) = match s.trim().split_once('/') {
        Some((ip, b)) => (ip.parse::<std::net::IpAddr>().ok()?, b.parse::<u8>().ok()?),
        None => {
            let ip: std::net::IpAddr = s.trim().parse().ok()?;
            (ip, if ip.is_ipv4() { 32 } else { 128 })
        }
    };
    (bits <= if ip.is_ipv4() { 32 } else { 128 }).then_some((ip, bits))
}

fn in_net(ip: std::net::IpAddr, (net, bits): (std::net::IpAddr, u8)) -> bool {
    // IPv4 dentro de IPv6 ("::ffff:10.0.0.5") conta como IPv4.
    let ip = match ip {
        std::net::IpAddr::V6(v) => v.to_ipv4_mapped().map(std::net::IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    };
    match (ip, net) {
        (std::net::IpAddr::V4(a), std::net::IpAddr::V4(n)) => bits == 0 || (u32::from(a) >> (32 - bits as u32)) == (u32::from(n) >> (32 - bits as u32)),
        (std::net::IpAddr::V6(a), std::net::IpAddr::V6(n)) => bits == 0 || (u128::from(a) >> (128 - bits as u32)) == (u128::from(n) >> (128 - bits as u32)),
        _ => false,
    }
}

impl State {
    async fn save_ids(&self) {
        let j = serde_json::to_vec_pretty(&*self.ids.lock().await);
        if let Ok(j) = j {
            let p = self.data.join("ids.json");
            let _ = tokio::task::spawn_blocking(move || gestao::write_private(&p, &j)).await;
        }
    }

    async fn save_known(&self) {
        let j = serde_json::to_vec_pretty(&*self.known.lock().await);
        if let Ok(j) = j {
            let p = self.data.join("dispositivos.json");
            let _ = tokio::task::spawn_blocking(move || gestao::write_private(&p, &j)).await;
        }
    }

    /// O próprio computador ou um proxy configurado.
    fn trusted(&self, ip: std::net::IpAddr) -> bool {
        let local = match ip {
            std::net::IpAddr::V4(v) => v.is_loopback(),
            std::net::IpAddr::V6(v) => v.is_loopback() || v.to_ipv4_mapped().is_some_and(|m| m.is_loopback()),
        };
        local || self.proxies.iter().any(|n| in_net(ip, *n))
    }

    /// Reserva uma vaga de conexão (`None` = cheio).
    fn slot(self: &Arc<Self>, ip: std::net::IpAddr) -> Option<Slot> {
        let mut c = self.conns.lock().unwrap_or_else(|e| e.into_inner());
        let total: usize = c.values().sum();
        // Atrás de proxy todos chegam com o IP dele: só o limite total vale.
        let key = if self.trusted(ip) { None } else { Some(ip) };
        let k = key.unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
        let mine = c.get(&k).copied().unwrap_or(0);
        if total >= MAX_CONNS || (key.is_some() && mine >= MAX_CONNS_PER_IP) {
            return None;
        }
        c.insert(k, mine + 1);
        Some(Slot { state: self.clone(), ip: key })
    }

    /// Esquece IDs que não aparecem há mais de `ID_UNUSED_DAYS` dias e não
    /// são de nenhuma empresa (sem isto, `ids.json` só crescia).
    async fn expire_ids(&self) {
        let limit = now_secs().saturating_sub(ID_UNUSED_DAYS * 86_400);
        let online: Vec<String> = self.online.lock().await.keys().cloned().collect();
        let managed: Vec<String> = self.gestao.lock().await.devices.keys().cloned().collect();
        let old: Vec<String> = self.known.lock().await.iter().filter(|(id, k)| k.seen > 0 && k.seen < limit && !online.contains(id) && !managed.contains(id)).map(|(id, _)| id.clone()).collect();
        if old.is_empty() {
            return;
        }
        self.ids.lock().await.retain(|_, id| !old.contains(id));
        self.known.lock().await.retain(|id, _| !old.contains(id));
        self.save_ids().await;
        self.save_known().await;
        eprintln!("[~] {} IDs sem uso há mais de {ID_UNUSED_DAYS} dias foram esquecidos", old.len());
    }

    /// O que o técnico vê no painel (`None` se a conta não existe mais).
    async fn overview(&self, user: &str) -> Option<Overview> {
        let online: HashMap<String, (String, String, String)> = self.online.lock().await.iter().filter_map(|(id, v)| v.last().map(|d| (id.clone(), (d.name.clone(), d.os.clone(), d.ip.clone())))).collect();
        let known = self.known.lock().await.clone();
        let g = self.gestao.lock().await.clone();
        let mut requests: Vec<HelpRequest> = self.help.lock().await.values().cloned().collect();
        let me = g.tech(user)?;
        let tech = |t: &TechRec| elo_proto::ctrl::Tech { user: t.user.clone(), name: t.name.clone(), admin: t.admin, keys: t.keys.iter().map(|k| elo_proto::ctrl::TechKey { key: k.key.clone(), cert: k.cert.clone() }).collect() };
        let mut companies: Vec<elo_proto::ctrl::Company> = g.companies.iter().map(|c| elo_proto::ctrl::Company { id: c.id.clone(), name: c.name.clone(), key: c.key.clone() }).collect();
        companies.sort_by_key(|c| c.name.to_lowercase());
        let mut ids: Vec<&String> = known.keys().chain(g.devices.keys()).collect();
        ids.sort();
        ids.dedup();
        let now = now_secs();
        let mut devices: Vec<elo_proto::ctrl::DeviceEntry> = ids
            .into_iter()
            .map(|id| {
                let k = known.get(id).cloned().unwrap_or_default();
                let d = g.devices.get(id).cloned().unwrap_or_default();
                let on = online.get(id);
                elo_proto::ctrl::DeviceEntry {
                    id: id.clone(),
                    name: on.map(|o| o.0.clone()).unwrap_or(k.name),
                    os: on.map(|o| o.1.clone()).unwrap_or(k.os),
                    alias: d.alias,
                    notes: d.notes,
                    company: g.company_of(id),
                    online: on.is_some(),
                    last_seen: if on.is_some() { now } else { k.seen },
                    ip: on.map(|o| o.2.clone()).unwrap_or(k.ip),
                }
            })
            .collect();
        devices.sort_by_key(|d| (d.company.as_ref().and_then(|c| g.company_name(c)).unwrap_or_default().to_lowercase(), if d.alias.is_empty() { d.name.to_lowercase() } else { d.alias.to_lowercase() }));
        requests.sort_by_key(|r| r.since);
        Some(Overview { me: tech(me), companies, devices, requests, techs: if me.admin { g.techs.iter().map(tech).collect() } else { Vec::new() }, ca: g.ca.clone() })
    }

    /// Painel atualizado a todos os técnicos, juntando os avisos de meio
    /// segundo: antes, cada computador que entrava ou saía mandava o painel
    /// inteiro a todos os técnicos.
    async fn notify_techs(self: &Arc<Self>) {
        use std::sync::atomic::Ordering;
        if self.notify_queued.swap(true, Ordering::SeqCst) {
            return;
        }
        let st = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            st.notify_queued.store(false, Ordering::SeqCst);
            st.notify_now().await;
        });
    }

    /// Manda o painel atualizado a todos os técnicos logados.
    async fn notify_now(&self) {
        let list: Vec<(String, mpsc::Sender<FromServer>)> = self.techs_online.lock().await.iter().map(|t| (t.user.clone(), t.tx.clone())).collect();
        for (user, tx) in list {
            if let Some(o) = self.overview(&user).await {
                let _ = tx.try_send(FromServer::Overview(o));
            }
            if let Some(i) = self.org_info(&user).await {
                let _ = tx.try_send(FromServer::Org(i));
            }
        }
    }

    fn save_gestao(&self, g: &Gestao) {
        g.save(&self.data);
    }

    /// Registro da organização (`organizacao.jsonl`): pedidos de entrada,
    /// aprovações, entradas de técnicos, acessos negados e o servidor fechado.
    async fn log_org(&self, mut line: serde_json::Value) {
        line["quando"] = now_secs().into();
        let p = self.data.join("organizacao.jsonl");
        let _ = tokio::task::spawn_blocking(move || append_log(&p, &format!("{line}\n"))).await;
    }

    /// Administradores: a organização e os pedidos de entrada (`None` para os outros).
    async fn org_info(&self, user: &str) -> Option<elo_proto::ctrl::OrgInfo> {
        let g = self.gestao.lock().await;
        if !g.tech(user)?.admin {
            return None;
        }
        let mut requests: Vec<elo_proto::ctrl::JoinRequest> = g
            .requests
            .iter()
            .map(|r| elo_proto::ctrl::JoinRequest { user: r.user.clone(), name: r.name.clone(), email: r.email.clone(), phone: r.phone.clone(), key: r.key.clone(), ip: r.ip.clone(), device: r.device.clone(), since: r.since, sso: !r.sso_sub.is_empty() })
            .collect();
        requests.sort_by_key(|r| r.since);
        let members = g.techs.iter().map(|t| elo_proto::ctrl::Member { user: t.user.clone(), email: t.email.clone(), phone: t.phone.clone(), approved_by: t.approved_by.clone(), since: t.since, sso: !t.sso_sub.is_empty() }).collect();
        Some(elo_proto::ctrl::OrgInfo { name: g.org.name.clone(), private: g.org.private, code: gestao::pretty_code(&g.org.code), requests, members, sso: g.org.sso.clone() })
    }

    async fn log_session(&self, line: serde_json::Value) {
        let p = self.data.join("sessoes.jsonl");
        let _ = tokio::task::spawn_blocking(move || append_log(&p, &format!("{line}\n"))).await;
    }
}

/// Apaga do histórico as sessões terminadas há mais de `days` dias.
fn prune_log(data: &Path, days: u32) {
    if days == 0 {
        return;
    }
    let p = data.join("sessoes.jsonl");
    let _g = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(text) = std::fs::read_to_string(&p) else { return };
    let limit = now_secs().saturating_sub(days as u64 * 86_400);
    let keep: Vec<&str> = text.lines().filter(|l| serde_json::from_str::<serde_json::Value>(l).ok().and_then(|v| v["fim"].as_u64()).is_none_or(|fim| fim >= limit)).collect();
    if keep.len() == text.lines().count() {
        return;
    }
    let body = if keep.is_empty() { String::new() } else { format!("{}\n", keep.join("\n")) };
    gestao::write_private(&p, body.as_bytes());
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Respostas à espera de cada conexão de controle.
const OUTBOX: usize = 256;
/// Mensagens de controle por segundo em cada conexão.
const MAX_FRAMES_PER_SEC: u32 = 120;
/// IDs novos por endereço e por dia (uma empresa instalando em massa cabe aqui).
const NEW_IDS_PER_DAY: usize = 200;

/// Texto do cliente, curto, numa linha e sem caracteres de controle nem
/// invisíveis (vai para o disco, os registros e a tela dos técnicos).
fn short_text(s: &str) -> String {
    elo_proto::plain_text(s, 64)
}

/// Nome de quem pede acesso sem conta de técnico: sem parênteses, para não
/// se passar por "Fulano (técnico)", que só o servidor escreve.
fn requester_name(s: &str) -> String {
    short_text(&s.replace(['(', ')', '[', ']'], " "))
}

/// A entrada de técnico desta conexão ainda vale? (conta removida, senha
/// trocada ou entrada vencida derrubam o acesso na hora, não só na próxima vez).
async fn tech_valid(state: &State, user: &str, token_h: &Option<String>) -> bool {
    let g = state.gestao.lock().await;
    g.tech(user).zip(token_h.as_ref()).is_some_and(|(t, h)| t.token_ok(h, now_secs()))
}

async fn control(state: Arc<State>, s: BoxStream, peer: SocketAddr, token: [u8; 32], name: String, os: String, version: u32, mac: String) {
    let (mut rd, mut wr) = tokio::io::split(s);
    if version != elo_proto::PROTOCOL_VERSION {
        let _ = write_msg(&mut wr, &FromServer::Error { code: ErrorCode::Version, message: "atualize o Elo para conectar".into() }).await;
        return;
    }
    if !state.limits.lock().await.allow(&format!("hello:{}", peer.ip()), 30) {
        let _ = write_msg(&mut wr, &FromServer::Error { code: ErrorCode::RateLimited, message: "muitas tentativas, aguarde um minuto".into() }).await;
        return;
    }
    // Nome e sistema vêm do cliente e vão para o disco e para a tela dos técnicos.
    let name = short_text(&name);
    let os = short_text(&os);
    let key = format!("{:x}", Sha256::digest(token));
    // Servidor fechado da organização: quem ainda não entrou mostra o código
    // de acesso, um convite de empresa ou o token de uma conta, antes de ganhar ID.
    let mut admit: Option<&str> = None;
    {
        let known_id = state.ids.lock().await.get(&key).cloned();
        let (private, org, ok) = {
            let g = state.gestao.lock().await;
            (g.org.private, g.org.name.clone(), known_id.as_deref().is_some_and(|id| g.admitted(id)))
        };
        if private && !ok {
            if write_msg(&mut wr, &FromServer::AccessRequired { org }).await.is_err() {
                return;
            }
            let Ok(Ok(f)) = tokio::time::timeout(Duration::from_secs(30), read_frame(&mut rd)).await else { return };
            let Ok(ToServer::Access { code, invite, tech_token }) = postcard::from_bytes::<ToServer>(&f) else { return };
            // Contra quem tenta adivinhar o código (o código tem ~79 bits).
            if !state.limits.lock().await.allow(&format!("acesso:{}", peer.ip()), 30) {
                let _ = write_msg(&mut wr, &FromServer::Error { code: ErrorCode::RateLimited, message: "muitas tentativas, aguarde um minuto".into() }).await;
                return;
            }
            let how = {
                let mut g = state.gestao.lock().await;
                if g.code_ok(&code) {
                    Some("codigo")
                } else if invite.as_ref().is_some_and(|(c, k)| g.companies.iter().any(|x| x.id == *c && x.key == *k)) {
                    Some("convite")
                } else if tech_token.as_deref().is_some_and(|t| g.by_token(t).is_some()) {
                    Some("conta")
                } else {
                    None
                }
            };
            if how.is_none() {
                eprintln!("[organização] código de acesso errado de {peer}");
                state.log_org(serde_json::json!({"evento": "acesso_negado", "computador": name, "ip": peer.ip().to_string()})).await;
                let _ = write_msg(&mut wr, &FromServer::Error { code: ErrorCode::Access, message: "código de acesso inválido ou trocado: peça o código atual ao administrador da organização".into() }).await;
                return;
            }
            admit = how;
        }
    }
    let mut new_id = false;
    let id = {
        let mut ids = state.ids.lock().await;
        if let Some(id) = ids.get(&key) {
            id.clone()
        } else {
            // Cada token novo cria um ID permanente: sem limite, enche o disco.
            if !state.limits.lock().await.allow_in(&format!("novo-id:{}", peer.ip()), NEW_IDS_PER_DAY, Duration::from_secs(24 * 3600)) {
                drop(ids);
                let _ = write_msg(&mut wr, &FromServer::Error { code: ErrorCode::RateLimited, message: "muitos computadores novos vindos deste endereço hoje; tente amanhã".into() }).await;
                return;
            }
            new_id = true;
            let used: std::collections::HashSet<String> = ids.values().cloned().collect();
            let mut rng = rand::thread_rng();
            let id = loop {
                let n: u32 = rng.gen_range(100_000_000..1_000_000_000);
                let s = n.to_string();
                if !used.contains(&s) {
                    break s;
                }
            };
            ids.insert(key, id.clone());
            id
        }
    };
    if new_id {
        state.save_ids().await;
    }
    if let Some(how) = admit {
        {
            let mut g = state.gestao.lock().await;
            g.devices.entry(id.clone()).or_default().admitted = true;
            state.save_gestao(&g);
        }
        eprintln!("[organização] {id} ({name}) entrou no servidor ({how})");
        state.log_org(serde_json::json!({"evento": "entrou_no_servidor", "como": how, "id": id, "computador": name, "ip": peer.ip().to_string()})).await;
    }
    let (tx, mut rx) = mpsc::channel::<FromServer>(OUTBOX);
    {
        let mut on = state.online.lock().await;
        on.entry(id.clone()).or_default().push(Device { tx: tx.clone(), name: name.clone(), os: os.clone(), ip: peer.ip().to_string(), since: now_secs() });
        let k = Known { name: name.clone(), os: os.clone(), mac: if elo_proto::ctrl::magic_packet(&mac).is_some() { mac.clone() } else { String::new() }, ip: peer.ip().to_string(), seen: now_secs() };
        let changed = {
            let mut known = state.known.lock().await;
            let old = known.get(&id).map(|o| (o.name.clone(), o.os.clone(), o.mac.clone(), o.ip.clone()));
            let new = (k.name.clone(), k.os.clone(), k.mac.clone(), k.ip.clone());
            // Sem MAC agora (ex.: versão antiga) não apaga o que já se sabia.
            let mac = if k.mac.is_empty() { old.as_ref().map(|o| o.2.clone()).unwrap_or_default() } else { k.mac.clone() };
            known.insert(id.clone(), Known { mac, ..k });
            old != Some(new)
        };
        if changed {
            state.save_known().await;
        }
    }
    eprintln!("[+] {id} ({name}, {os}) de {peer}");
    // Welcome + recursos deste servidor (apps antigos ignoram o resto do quadro).
    let features = server_features(&state.gestao.lock().await.org);
    let welcome = postcard::to_stdvec(&FromServer::Welcome { id: id.clone() }).and_then(|mut v| postcard::to_stdvec(&features).map(|f| {
        v.extend(f);
        v
    }));
    let Ok(welcome) = welcome else { return };
    if write_raw(&mut wr, &welcome).await.is_err() {
        return;
    }
    state.notify_techs().await;
    // Desta conexão: técnico logado (usuário, nome) e o token usado.
    let conn: u64 = rand::thread_rng().r#gen();
    let mut tech: Option<(String, String)> = None;
    let mut token_h: Option<String> = None;
    // Login pela conta da organização em andamento: o `nonce` entregue e quando.
    let mut sso_nonce: Option<(String, Instant)> = None;
    // Códigos de suporte errados digitados nesta conexão (contra adivinhação).
    let mut support_misses: Vec<Instant> = Vec::new();
    let err = |code: ErrorCode, m: &str| {
        let _ = tx.try_send(FromServer::Error { code, message: m.into() });
    };
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            if write_msg(&mut wr, &m).await.is_err() {
                break;
            }
        }
    });
    let mut window = (Instant::now(), 0u32);
    loop {
        let frame = match tokio::time::timeout(Duration::from_secs(90), read_frame(&mut rd)).await {
            Ok(Ok(f)) => f,
            _ => break,
        };
        // Quem manda sem parar, ou não lê as respostas, perde a conexão: sem isto
        // a fila de saída crescia até acabar a memória do servidor.
        if window.0.elapsed() >= Duration::from_secs(1) {
            window = (Instant::now(), 0);
        }
        window.1 += 1;
        if window.1 > MAX_FRAMES_PER_SEC || tx.capacity() == 0 {
            break;
        }
        let Ok(m) = postcard::from_bytes::<ToServer>(&frame) else { break };
        if matches!(m, ToServer::Connect { .. } | ToServer::Wake { .. } | ToServer::Manage(_))
            && let Some((user, _)) = &tech
            && !tech_valid(&state, user, &token_h).await
        {
            tech = None;
            token_h = None;
            state.techs_online.lock().await.retain(|t| t.conn != conn);
            err(ErrorCode::Auth, "sua entrada de técnico não vale mais (conta removida, senha trocada ou entrada vencida): entre de novo");
            continue;
        }
        match m {
            ToServer::Ping => {
                let _ = tx.try_send(FromServer::Pong);
            }
            ToServer::Connect { target, from_name } => {
                let target = elo_proto::ctrl::clean_id(&target);
                let ok_ip = state.limits.lock().await.allow(&format!("connect:{}", peer.ip()), 20);
                if !ok_ip {
                    let _ = tx.try_send(FromServer::Error { code: ErrorCode::RateLimited, message: "muitas tentativas de conexão; aguarde um minuto".into() });
                    continue;
                }
                // Só IDs que existem contam no limite do alvo, e técnicos não contam:
                // antes, 30 pedidos por minuto a um ID impediam o técnico de entrar.
                let exists = target.len() == 9 && target.bytes().all(|b| b.is_ascii_digit()) && state.ids.lock().await.values().any(|v| *v == target);
                if !exists {
                    let _ = tx.try_send(FromServer::Error { code: ErrorCode::NotFound, message: "ID não encontrado".into() });
                    continue;
                }
                let ok_target = tech.is_some() || state.limits.lock().await.allow(&format!("target:{target}"), 30);
                if !ok_target {
                    let _ = tx.try_send(FromServer::Error { code: ErrorCode::RateLimited, message: "muitas tentativas de conexão; aguarde um minuto".into() });
                    continue;
                }
                if target == id {
                    let _ = tx.try_send(FromServer::Error { code: ErrorCode::BadRequest, message: "esse é o ID deste computador".into() });
                    continue;
                }
                // Computadores de empresa (Elo Cliente): só recebem, e só de técnicos.
                let (mine, theirs) = {
                    let g = state.gestao.lock().await;
                    (g.company_of(&id), g.company_of(&target))
                };
                if mine.is_some() {
                    err(ErrorCode::BadRequest, "este computador é de uma empresa (Elo Cliente): ele só recebe conexões");
                    continue;
                }
                if theirs.is_some() && tech.is_none() {
                    err(ErrorCode::BadRequest, "esse computador é atendido por uma empresa e só aceita conexões dos técnicos dela (entre com a sua conta de técnico)");
                    continue;
                }
                let from_name = match &tech {
                    Some((_, tname)) => format!("{tname} (técnico)"),
                    None => requester_name(&from_name),
                };
                let on = state.online.lock().await;
                let Some(host) = on.get(&target).and_then(|v| v.last()) else {
                    let known = state.ids.lock().await.values().any(|v| *v == target);
                    let _ = tx.try_send(FromServer::Error { code: if known { ErrorCode::Offline } else { ErrorCode::NotFound }, message: if known { "o computador está desligado ou sem o Elo aberto".into() } else { "ID não encontrado".into() } });
                    continue;
                };
                let session: u64 = rand::thread_rng().r#gen();
                let secret: [u8; 16] = rand::thread_rng().r#gen();
                let _ = host.tx.try_send(FromServer::Incoming { session, secret, from_id: id.clone(), from_name: from_name.clone() });
                let _ = tx.try_send(FromServer::SessionReady { session, secret, target_name: host.name.clone(), target_os: host.os.clone() });
                drop(on);
                state.pending.lock().await.insert(session, Pending { secret, host_id: target.clone(), viewer_id: id.clone(), created: Instant::now(), waiting: None, tech: tech.as_ref().map(|t| t.0.clone()) });
                // Técnico entrando num computador que pediu ajuda: o pedido é dele.
                if let Some((_, tname)) = &tech {
                    let taken = state.help.lock().await.get_mut(&target).map(|r| r.taken_by = Some(tname.clone())).is_some();
                    if taken {
                        if let Some(d) = state.online.lock().await.get(&target).and_then(|v| v.last()) {
                            let _ = d.tx.try_send(FromServer::HelpStatus { taken_by: Some(tname.clone()) });
                        }
                        state.notify_techs().await;
                    }
                }
            }
            ToServer::Wake { target } => {
                let target = elo_proto::ctrl::clean_id(&target);
                if !state.limits.lock().await.allow(&format!("wake:{}", peer.ip()), 10) {
                    let _ = tx.try_send(FromServer::Error { code: ErrorCode::RateLimited, message: "muitos pedidos para ligar computadores; aguarde um minuto".into() });
                    continue;
                }
                if tech.is_none() && state.gestao.lock().await.company_of(&target).is_some() {
                    err(ErrorCode::BadRequest, "só os técnicos da empresa podem ligar esse computador");
                    continue;
                }
                if state.online.lock().await.contains_key(&target) {
                    let _ = tx.try_send(FromServer::Error { code: ErrorCode::BadRequest, message: "esse computador já está ligado e com o Elo aberto".into() });
                    continue;
                }
                let Some(k) = state.known.lock().await.get(&target).cloned().filter(|k| !k.mac.is_empty()) else {
                    let _ = tx.try_send(FromServer::Error { code: ErrorCode::NotFound, message: "o servidor ainda não sabe o endereço da placa de rede desse computador (abra nele uma vez a versão nova do Elo)".into() });
                    continue;
                };
                // O próprio servidor manda na rede dele (servidor embutido no escritório)...
                let mac = k.mac.clone();
                let _ = tokio::task::spawn_blocking(move || elo_proto::ctrl::wake_on_lan(&mac)).await;
                // ...e os Elos online na mesma rede do alvo (mesmo IP público) também.
                let mut relays = 0u32;
                for (oid, devs) in state.online.lock().await.iter() {
                    if let Some(d) = devs.last()
                        && d.ip == k.ip
                        && *oid != target
                    {
                        let _ = d.tx.try_send(FromServer::WakeRequest { mac: k.mac.clone() });
                        relays += 1;
                    }
                }
                eprintln!("[~] {id} pediu para ligar {target} ({relays} na rede dele)");
                let _ = tx.try_send(FromServer::WakeSent { target, relays });
            }
            ToServer::Decline { session } => {
                if let Some(p) = state.pending.lock().await.remove(&session)
                    && let Some(v) = state.online.lock().await.get(&p.viewer_id).and_then(|v| v.last())
                {
                    let _ = v.tx.try_send(FromServer::Declined { session });
                }
            }
            ToServer::JoinCompany { company, key } => {
                if !state.limits.lock().await.allow(&format!("convite:{}", peer.ip()), 10) {
                    err(ErrorCode::RateLimited, "muitas tentativas; aguarde um minuto");
                    continue;
                }
                let joined = {
                    let mut g = state.gestao.lock().await;
                    let ca = g.ca.clone();
                    let c = g.companies.iter().find(|c| c.id == company).cloned();
                    // Quem já é da empresa continua mesmo se a chave do convite mudou.
                    let already = g.company_of(&id).as_deref() == Some(company.as_str());
                    match c {
                        Some(c) if already || c.key == key => {
                            g.devices.entry(id.clone()).or_default().company = Some(c.id.clone());
                            state.save_gestao(&g);
                            Some((c.name, ca))
                        }
                        _ => None,
                    }
                };
                match joined {
                    Some((name, ca)) => {
                        let _ = tx.try_send(FromServer::Company { name, ca });
                        state.notify_techs().await;
                    }
                    None => err(ErrorCode::BadRequest, "código de convite inválido ou trocado: peça um novo à empresa de suporte"),
                }
            }
            ToServer::Login { user, password, setup, name: display, key } => {
                if !state.limits.lock().await.allow(&format!("login:{}", peer.ip()), 10) {
                    err(ErrorCode::RateLimited, "muitas tentativas de entrar; aguarde um minuto");
                    continue;
                }
                let user = gestao::norm_user(&user);
                // Por usuário também: vários IPs não somam tentativas sem fim na mesma conta.
                if !state.limits.lock().await.allow_in(&format!("login-usuario:{user}"), 10, Duration::from_secs(900)) {
                    err(ErrorCode::RateLimited, "muitas tentativas para esse usuário; aguarde 15 minutos");
                    continue;
                }
                if user.is_empty() || password.chars().count() < 8 {
                    err(ErrorCode::Auth, "informe o usuário e uma senha de 8 caracteres ou mais");
                    continue;
                }
                let has_techs = !state.gestao.lock().await.techs.is_empty();
                if let Some(code) = setup {
                    let valid = !has_techs && state.setup.lock().await.as_deref() == Some(code.trim().to_lowercase().as_str());
                    if !valid {
                        err(ErrorCode::Auth, "código de primeiro acesso inválido (ou o servidor já tem técnicos)");
                        continue;
                    }
                    let pw = password.clone();
                    let Ok(Ok(hash)) = tokio::task::spawn_blocking(move || gestao::hash_password(&pw)).await else {
                        err(ErrorCode::BadRequest, "não foi possível guardar a senha");
                        continue;
                    };
                    {
                        let mut g = state.gestao.lock().await;
                        let name = if display.trim().is_empty() { user.clone() } else { display.trim().to_string() };
                        g.techs.push(TechRec { user: user.clone(), name, hash, admin: true, since: now_secs(), ..Default::default() });
                        state.save_gestao(&g);
                    }
                    *state.setup.lock().await = None;
                    gestao::remove_setup_file(&state.data);
                    eprintln!("[técnico] administrador {user:?} criado");
                } else {
                    if !has_techs {
                        let _ = tx.try_send(FromServer::NeedsSetup);
                        continue;
                    }
                    // Pedido de entrada ainda não aprovado: mostra que está esperando.
                    let pending = state.gestao.lock().await.requests.iter().find(|r| r.user == user).map(|r| (r.hash.clone(), r.name.clone()));
                    if let Some((h, rname)) = pending {
                        let pw = password.clone();
                        let ok = tokio::task::spawn_blocking(move || gestao::verify_password(&h, &pw)).await.unwrap_or(false);
                        if !ok {
                            err(ErrorCode::Auth, "usuário ou senha incorretos");
                            continue;
                        }
                        let token = gestao::random_text(32);
                        {
                            let mut g = state.gestao.lock().await;
                            if let Some(r) = g.requests.iter_mut().find(|r| r.user == user) {
                                r.token = gestao::token_hash(&token);
                            }
                            state.save_gestao(&g);
                        }
                        wait_approval(&state, conn, &tx, &user).await;
                        let _ = tx.try_send(FromServer::Pending { user, name: rname, token });
                        continue;
                    }
                    let hash = state.gestao.lock().await.tech(&user).map(|t| t.hash.clone());
                    let pw = password.clone();
                    // Sem o usuário, gasta o mesmo tempo (não revela quem existe).
                    let ok = tokio::task::spawn_blocking(move || match hash {
                        Some(h) => gestao::verify_password(&h, &pw),
                        None => {
                            let _ = gestao::hash_password(&pw);
                            false
                        }
                    })
                    .await
                    .unwrap_or(false);
                    let sso_only = {
                        let g = state.gestao.lock().await;
                        let admin = g.tech(&user).is_some_and(|t| t.admin);
                        (g.org.sso.enabled() && g.org.sso.only_sso && !admin).then(|| sso_label(&g.org.sso))
                    };
                    if ok && let Some(label) = sso_only {
                        err(ErrorCode::Auth, &format!("esta organização entra só pela conta dela: use o botão \"{label}\""));
                        continue;
                    }
                    if !ok {
                        eprintln!("[técnico] senha errada para {user:?} de {peer}");
                        state.log_org(serde_json::json!({"evento": "senha_errada", "usuario": user, "id": id, "ip": peer.ip().to_string()})).await;
                        err(ErrorCode::Auth, "usuário ou senha incorretos");
                        continue;
                    }
                }
                let token = gestao::random_text(32);
                let me = {
                    let mut g = state.gestao.lock().await;
                    let me = g.techs.iter_mut().find(|t| t.user == user).map(|t| {
                        let h = gestao::token_hash(&token);
                        t.tokens.push(h.clone());
                        t.token_seen.insert(h, now_secs());
                        let n = t.tokens.len();
                        if n > 20 {
                            t.tokens.drain(..n - 20);
                        }
                        t.prune_tokens(now_secs());
                        t.note_key(&key, now_secs());
                        (t.user.clone(), t.name.clone(), t.admin)
                    });
                    state.save_gestao(&g);
                    me
                };
                let Some((user, name, admin)) = me else { continue };
                state.log_org(serde_json::json!({"evento": "login", "usuario": user, "nome": name, "id": id, "ip": peer.ip().to_string()})).await;
                token_h = Some(gestao::token_hash(&token));
                enter_tech(&state, conn, &tx, &user, &name, admin, token).await;
                tech = Some((user, name));
            }
            ToServer::Resume { token, key } => {
                if !state.limits.lock().await.allow(&format!("login:{}", peer.ip()), 30) {
                    err(ErrorCode::RateLimited, "muitas tentativas de entrar; aguarde um minuto");
                    continue;
                }
                let me = {
                    let mut g = state.gestao.lock().await;
                    let me = g.by_token(&token).map(|t| (t.user.clone(), t.name.clone(), t.admin));
                    // A validade foi renovada (e a chave do app anotada): grava.
                    if let Some((user, ..)) = &me {
                        if let Some(t) = g.techs.iter_mut().find(|t| t.user == *user) {
                            t.note_key(&key, now_secs());
                        }
                        state.save_gestao(&g);
                    }
                    me
                };
                match me {
                    Some((user, name, admin)) => {
                        token_h = Some(gestao::token_hash(&token));
                        enter_tech(&state, conn, &tx, &user, &name, admin, token).await;
                        tech = Some((user, name));
                    }
                    None => {
                        // Pedido de entrada: continua esperando a aprovação.
                        let req = state.gestao.lock().await.request_by_token(&token).map(|r| (r.user.clone(), r.name.clone()));
                        match req {
                            Some((user, rname)) => {
                                wait_approval(&state, conn, &tx, &user).await;
                                let _ = tx.try_send(FromServer::Pending { user, name: rname, token });
                            }
                            None => err(ErrorCode::Auth, "a entrada de técnico expirou: entre de novo com usuário e senha"),
                        }
                    }
                }
            }
            ToServer::SsoStart => {
                if !state.limits.lock().await.allow(&format!("sso:{}", peer.ip()), 10) {
                    err(ErrorCode::RateLimited, "muitas tentativas de entrar; aguarde um minuto");
                    continue;
                }
                let cfg = state.gestao.lock().await.org.sso.clone();
                if !cfg.enabled() {
                    err(ErrorCode::BadRequest, "a organização ainda não configurou o login pela conta dela");
                    continue;
                }
                let st = state.clone();
                let issuer = cfg.issuer.clone();
                let p = match tokio::task::spawn_blocking(move || provider(&st, &issuer)).await {
                    Ok(Ok(p)) => p,
                    Ok(Err(e)) => {
                        eprintln!("[organização] provedor de login: {e}");
                        err(ErrorCode::BadRequest, &format!("o servidor não conseguiu falar com o provedor de login da organização: {e}"));
                        continue;
                    }
                    Err(_) => continue,
                };
                let nonce = gestao::random_text(32);
                sso_nonce = Some((nonce.clone(), Instant::now()));
                let _ = tx.try_send(FromServer::Sso(elo_proto::ctrl::SsoStart { label: sso_label(&cfg), authorize: p.authorize, token: p.token, client_id: cfg.client_id.trim().to_string(), client_secret: cfg.client_secret.trim().to_string(), nonce }));
            }
            ToServer::SsoLogin { id_token, key } => {
                if !state.limits.lock().await.allow(&format!("login:{}", peer.ip()), 10) {
                    err(ErrorCode::RateLimited, "muitas tentativas de entrar; aguarde um minuto");
                    continue;
                }
                // O nonce vale uma vez e por dez minutos.
                let nonce = sso_nonce.take().filter(|(_, at)| at.elapsed() < Duration::from_secs(600)).map(|(n, _)| n).unwrap_or_default();
                let cfg = state.gestao.lock().await.org.sso.clone();
                if !cfg.enabled() {
                    err(ErrorCode::BadRequest, "a organização ainda não configurou o login pela conta dela");
                    continue;
                }
                let st = state.clone();
                let checked = tokio::task::spawn_blocking(move || check_id_token(&st, &cfg, &id_token, &nonce)).await.unwrap_or_else(|_| Err("falha interna".into()));
                let who = match checked {
                    Ok(w) => w,
                    Err(e) => {
                        eprintln!("[organização] login pela conta da organização recusado de {peer}: {e}");
                        state.log_org(serde_json::json!({"evento": "sso_recusado", "motivo": e, "id": id, "ip": peer.ip().to_string()})).await;
                        err(ErrorCode::Auth, &e);
                        continue;
                    }
                };
                enum Outcome {
                    In(String, String, bool, String),
                    Wait(String, String, String),
                }
                let outcome = {
                    let mut g = state.gestao.lock().await;
                    let auto = g.org.sso.auto_approve;
                    let now = now_secs();
                    // A pessoa é a mesma do provedor (`sub`); o e-mail só liga uma
                    // conta antiga que nunca entrou pelo provedor.
                    let by_sub = g.techs.iter().position(|t| t.sso_sub == who.sub);
                    let by_email = g.techs.iter().position(|t| t.user == who.email && t.sso_sub.is_empty());
                    let out = if let Some(i) = by_sub.or(by_email) {
                        let t = &mut g.techs[i];
                        t.sso_sub = who.sub.clone();
                        if t.email.is_empty() {
                            t.email = who.email.clone();
                        }
                        let user = t.user.clone();
                        new_entry(&mut g, &user, &key).map(|(u, n, a, tk)| Outcome::In(u, n, a, tk))
                    } else if g.techs.iter().any(|t| t.user == who.email) {
                        // Conta com esse e-mail já ligada a outra pessoa do provedor.
                        None
                    } else if let Some(r) = g.requests.iter_mut().find(|r| r.sso_sub == who.sub || r.user == who.email) {
                        let token = gestao::random_text(32);
                        r.token = gestao::token_hash(&token);
                        r.sso_sub = who.sub.clone();
                        Some(Outcome::Wait(r.user.clone(), r.name.clone(), token))
                    } else if auto {
                        g.techs.push(TechRec { user: who.email.clone(), name: who.name.clone(), email: who.email.clone(), approved_by: "login da organização".into(), since: now, sso_sub: who.sub.clone(), ..Default::default() });
                        new_entry(&mut g, &who.email, &key).map(|(u, n, a, tk)| Outcome::In(u, n, a, tk))
                    } else if g.requests.len() >= 100 {
                        None
                    } else {
                        let token = gestao::random_text(32);
                        let k = if elo_proto::cert::key_from_hex(&key).is_some() { key.clone() } else { String::new() };
                        g.requests.push(JoinRec { user: who.email.clone(), name: who.name.clone(), email: who.email.clone(), key: k, token: gestao::token_hash(&token), ip: peer.ip().to_string(), device: id.clone(), since: now, sso_sub: who.sub.clone(), ..Default::default() });
                        Some(Outcome::Wait(who.email.clone(), who.name.clone(), token))
                    };
                    state.save_gestao(&g);
                    out
                };
                match outcome {
                    Some(Outcome::In(user, name, admin, token)) => {
                        state.log_org(serde_json::json!({"evento": "login_sso", "usuario": user, "nome": name, "email": who.email, "id": id, "ip": peer.ip().to_string()})).await;
                        token_h = Some(gestao::token_hash(&token));
                        enter_tech(&state, conn, &tx, &user, &name, admin, token).await;
                        tech = Some((user, name));
                        state.notify_techs().await;
                    }
                    Some(Outcome::Wait(user, name, token)) => {
                        eprintln!("[organização] {user} pediu para entrar pela conta da organização (de {peer})");
                        state.log_org(serde_json::json!({"evento": "pedido", "via": "sso", "usuario": user, "nome": name, "email": who.email, "id": id, "computador": name, "ip": peer.ip().to_string()})).await;
                        wait_approval(&state, conn, &tx, &user).await;
                        let _ = tx.try_send(FromServer::Pending { user, name, token });
                        state.notify_techs().await;
                    }
                    None => err(ErrorCode::Auth, "não foi possível entrar: já existe uma conta com esse e-mail ligada a outra pessoa, ou há pedidos demais esperando aprovação"),
                }
            }
            ToServer::Register(r) => {
                if !state.limits.lock().await.allow_in(&format!("registro:{}", peer.ip()), 5, Duration::from_secs(3600)) {
                    err(ErrorCode::RateLimited, "muitos pedidos de entrada vindos deste endereço; tente mais tarde");
                    continue;
                }
                let rname = elo_proto::plain_text(&r.name, 80);
                let email = gestao::norm_user(&elo_proto::plain_text(&r.email, 120));
                let phone = short_text(&r.phone);
                let email_ok = !email.contains(char::is_whitespace) && email.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.starts_with('.') && !b.ends_with('.'));
                if rname.chars().count() < 3 || !email_ok {
                    err(ErrorCode::BadRequest, "informe o nome completo e um e-mail válido");
                    continue;
                }
                if r.password.chars().count() < 8 {
                    err(ErrorCode::BadRequest, "a senha precisa de 8 caracteres ou mais");
                    continue;
                }
                let problem = {
                    let g = state.gestao.lock().await;
                    if g.org.sso.enabled() && g.org.sso.only_sso {
                        Some("esta organização entra só pela conta dela: use o botão de login da organização")
                    } else if g.techs.is_empty() {
                        Some("este servidor ainda não tem administrador: crie primeiro a conta de administrador")
                    } else if g.tech(&email).is_some() {
                        Some("já existe uma conta com esse e-mail: entre com o e-mail e a senha")
                    } else if g.requests.iter().any(|x| x.user == email) {
                        Some("já há um pedido com esse e-mail esperando aprovação: entre com o e-mail e a senha para acompanhar")
                    } else if g.requests.len() >= 100 {
                        Some("há pedidos demais esperando aprovação; tente mais tarde")
                    } else {
                        None
                    }
                };
                if let Some(p) = problem {
                    err(ErrorCode::BadRequest, p);
                    continue;
                }
                let pw = r.password.clone();
                let Ok(Ok(hash)) = tokio::task::spawn_blocking(move || gestao::hash_password(&pw)).await else {
                    err(ErrorCode::BadRequest, "não foi possível guardar a senha");
                    continue;
                };
                let token = gestao::random_text(32);
                let key = if elo_proto::cert::key_from_hex(&r.key).is_some() { r.key.clone() } else { String::new() };
                let added = {
                    let mut g = state.gestao.lock().await;
                    // Outro pedido igual pode ter chegado enquanto a senha era guardada.
                    let free = g.tech(&email).is_none() && !g.requests.iter().any(|x| x.user == email);
                    if free {
                        g.requests.push(JoinRec { user: email.clone(), name: rname.clone(), email: email.clone(), phone: phone.clone(), hash, key, token: gestao::token_hash(&token), ip: peer.ip().to_string(), device: id.clone(), since: now_secs(), sso_sub: String::new() });
                        state.save_gestao(&g);
                    }
                    free
                };
                if !added {
                    err(ErrorCode::BadRequest, "já há um pedido com esse e-mail esperando aprovação");
                    continue;
                }
                eprintln!("[organização] {email} pediu para entrar (de {peer})");
                state.log_org(serde_json::json!({"evento": "pedido", "usuario": email, "nome": rname, "email": email, "telefone": phone, "id": id, "computador": name, "ip": peer.ip().to_string()})).await;
                wait_approval(&state, conn, &tx, &email).await;
                let _ = tx.try_send(FromServer::Pending { user: email, name: rname, token });
                state.notify_techs().await;
            }
            ToServer::Logout => {
                if let (Some((user, _)), Some(h)) = (tech.take(), token_h.take()) {
                    let mut g = state.gestao.lock().await;
                    if let Some(t) = g.techs.iter_mut().find(|t| t.user == user) {
                        t.tokens.retain(|x| *x != h);
                    }
                    state.save_gestao(&g);
                }
                state.techs_online.lock().await.retain(|t| t.conn != conn);
                state.tech_codes.lock().await.retain(|_, e| e.conn != conn);
            }
            ToServer::RequestHelp { message } => {
                let company = state.gestao.lock().await.company_of(&id);
                if company.is_none() {
                    err(ErrorCode::BadRequest, "este computador não está ligado a uma empresa de suporte");
                    continue;
                }
                let message: String = message.trim().chars().take(500).collect();
                eprintln!("[ajuda] {id} ({name}) pediu ajuda");
                state.help.lock().await.insert(id.clone(), HelpRequest { device: id.clone(), name: name.clone(), company, message, since: now_secs(), taken_by: None });
                let _ = tx.try_send(FromServer::HelpStatus { taken_by: None });
                state.notify_techs().await;
            }
            ToServer::CancelHelp => {
                state.support.lock().await.retain(|_, (dev, _, _)| *dev != id);
                if state.help.lock().await.remove(&id).is_some() {
                    state.notify_techs().await;
                }
            }
            ToServer::SupportCode => {
                let company = state.gestao.lock().await.company_of(&id);
                if company.is_none() {
                    err(ErrorCode::BadRequest, "este aparelho não está ligado a uma empresa de suporte");
                    continue;
                }
                let now = now_secs();
                let expires = now + elo_proto::ctrl::SUPPORT_CODE_SECS;
                let code = {
                    let mut sup = state.support.lock().await;
                    sup.retain(|_, (dev, _, exp)| *dev != id && *exp > now);
                    if sup.len() > 50_000 {
                        err(ErrorCode::RateLimited, "códigos de suporte demais abertos agora; tente de novo em alguns minutos");
                        continue;
                    }
                    let code = new_code(&sup);
                    sup.insert(code.clone(), (id.clone(), name.clone(), expires));
                    code
                };
                eprintln!("[ajuda] {id} ({name}) pediu suporte com código");
                // Aparece também na lista de pedidos de ajuda dos técnicos.
                state.help.lock().await.entry(id.clone()).or_insert_with(|| HelpRequest { device: id.clone(), name: name.clone(), company, message: String::new(), since: now, taken_by: None });
                let _ = tx.try_send(FromServer::SupportCode { code, expires });
                state.notify_techs().await;
            }
            ToServer::FindSupport { code } => {
                let Some((me, _)) = tech.clone() else {
                    err(ErrorCode::Auth, "entre com a sua conta de técnico");
                    continue;
                };
                support_misses.retain(|t| t.elapsed() < Duration::from_secs(600));
                if support_misses.len() >= 10 {
                    err(ErrorCode::RateLimited, "códigos errados demais: espere alguns minutos");
                    continue;
                }
                let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
                let now = now_secs();
                // Vale uma vez: quem achou o aparelho tira o código da lista.
                let found = {
                    let mut sup = state.support.lock().await;
                    match sup.remove(&code) {
                        Some(v) if v.2 > now => Some(v),
                        _ => None,
                    }
                };
                let Some((dev, dev_name, _)) = found else {
                    support_misses.push(Instant::now());
                    err(ErrorCode::NotFound, "código de suporte não encontrado ou vencido: peça para a pessoa tocar em \"Solicitar suporte\" de novo");
                    continue;
                };
                eprintln!("[ajuda] {me} usou o código de suporte de {dev} ({dev_name})");
                state.log_org(serde_json::json!({"evento": "codigo_suporte", "usuario": me, "id": dev, "computador": dev_name, "ip": peer.ip().to_string()})).await;
                if let Some(h) = state.help.lock().await.get_mut(&dev) {
                    h.taken_by = Some(me.clone());
                }
                state.notify_techs().await;
                let _ = tx.try_send(FromServer::SupportFound { code, id: dev, name: dev_name });
            }
            ToServer::TechCode => {
                let Some((me, me_name)) = tech.clone() else {
                    err(ErrorCode::Auth, "entre com a sua conta de técnico");
                    continue;
                };
                let now = now_secs();
                let expires = now + elo_proto::ctrl::SUPPORT_CODE_SECS;
                let code = {
                    let mut codes = state.tech_codes.lock().await;
                    codes.retain(|_, e| e.conn != conn && e.expires > now);
                    if codes.len() > 50_000 {
                        err(ErrorCode::RateLimited, "códigos de técnico demais abertos agora; tente de novo em alguns minutos");
                        continue;
                    }
                    let code = new_code(&codes);
                    codes.insert(code.clone(), TechCodeEntry { user: me.clone(), name: me_name.clone(), conn, tx: tx.clone(), expires });
                    code
                };
                let _ = tx.try_send(FromServer::TechCode { code, expires });
            }
            ToServer::ClaimTechCode { code, message } => {
                let company = state.gestao.lock().await.company_of(&id);
                let Some(company) = company else {
                    err(ErrorCode::BadRequest, "este aparelho não está ligado a uma empresa de suporte");
                    continue;
                };
                support_misses.retain(|t| t.elapsed() < Duration::from_secs(600));
                if support_misses.len() >= 10 {
                    err(ErrorCode::RateLimited, "códigos errados demais: espere alguns minutos");
                    continue;
                }
                let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
                let now = now_secs();
                // Vale uma vez: o primeiro aparelho que digitar leva o código.
                let found = {
                    let mut codes = state.tech_codes.lock().await;
                    match codes.remove(&code) {
                        Some(e) if e.expires > now => Some(e),
                        _ => None,
                    }
                };
                let Some(e) = found.filter(|e| !e.tx.is_closed()) else {
                    support_misses.push(Instant::now());
                    err(ErrorCode::NotFound, "código do técnico não encontrado ou vencido: confira o número com o técnico ou peça um novo");
                    continue;
                };
                if state.gestao.lock().await.tech(&e.user).is_none() {
                    err(ErrorCode::NotFound, "o técnico desse código não está mais cadastrado");
                    continue;
                }
                let message: String = message.trim().chars().take(500).collect();
                // Só o técnico do código fica sabendo (e conecta sozinho).
                if e.tx.try_send(FromServer::SupportFound { code: code.clone(), id: id.clone(), name: name.clone() }).is_err() {
                    err(ErrorCode::Offline, "o técnico desse código saiu do Elo: peça um novo código a ele");
                    continue;
                }
                eprintln!("[ajuda] {id} ({name}) digitou o código de {}", e.user);
                state.log_org(serde_json::json!({"evento": "codigo_tecnico", "usuario": e.user, "id": id, "computador": name, "empresa": company, "mensagem": message, "ip": peer.ip().to_string()})).await;
                let _ = tx.try_send(FromServer::TechClaimed { code, user: e.user, name: e.name });
            }
            ToServer::Manage(m) => {
                let Some((me, me_name)) = tech.clone() else {
                    err(ErrorCode::Auth, "entre com a sua conta de técnico");
                    continue;
                };
                let Some(admin) = state.gestao.lock().await.tech(&me).map(|t| t.admin) else {
                    tech = None;
                    state.techs_online.lock().await.retain(|t| t.conn != conn);
                    err(ErrorCode::Auth, "sua conta de técnico foi removida");
                    continue;
                };
                match manage(&state, &me, &me_name, admin, &id, m).await {
                    Ok(true) => state.notify_techs().await,
                    Ok(false) => {
                        if let Some(o) = state.overview(&me).await {
                            let _ = tx.try_send(FromServer::Overview(o));
                        }
                    }
                    Err(e) => err(ErrorCode::BadRequest, &e),
                }
            }
            _ => {}
        }
    }
    writer.abort();
    state.techs_online.lock().await.retain(|t| t.conn != conn);
    state.tech_codes.lock().await.retain(|_, e| e.conn != conn);
    state.waiting.lock().await.retain(|t| t.conn != conn);
    let gone = {
        let mut on = state.online.lock().await;
        let mut gone = false;
        if let Some(v) = on.get_mut(&id) {
            v.retain(|d| !d.tx.same_channel(&tx));
            if v.is_empty() {
                on.remove(&id);
                gone = true;
            }
        }
        gone
    };
    if gone {
        // Saiu: o pedido de ajuda (se havia) cai, e fica a hora em que foi visto.
        state.help.lock().await.remove(&id);
        if let Some(k) = state.known.lock().await.get_mut(&id) {
            k.seen = now_secs();
        }
        state.save_known().await;
    }
    state.notify_techs().await;
    eprintln!("[-] {id}");
}

/// Técnico entrou nesta conexão: registra e manda o painel.
/// Código que um técnico passou para a pessoa digitar no aparelho.
struct TechCodeEntry {
    user: String,
    name: String,
    /// Conexão do técnico: o aviso vai só para ela, e o código some quando ela cai.
    conn: u64,
    tx: mpsc::Sender<FromServer>,
    expires: u64,
}

/// Seis dígitos que não estão em uso em `taken`.
fn new_code<V>(taken: &HashMap<String, V>) -> String {
    loop {
        let code = format!("{:06}", rand::thread_rng().gen_range(0..1_000_000u32));
        if !taken.contains_key(&code) {
            return code;
        }
    }
}

async fn enter_tech(state: &Arc<State>, conn: u64, tx: &mpsc::Sender<FromServer>, user: &str, name: &str, admin: bool, token: String) {
    {
        let mut t = state.techs_online.lock().await;
        t.retain(|x| x.conn != conn);
        t.push(TechConn { conn, user: user.to_string(), tx: tx.clone() });
    }
    eprintln!("[técnico] {user} entrou");
    let _ = tx.try_send(FromServer::LoggedIn { user: user.to_string(), name: name.to_string(), admin, token });
    if let Some(o) = state.overview(user).await {
        let _ = tx.try_send(FromServer::Overview(o));
    }
    if let Some(i) = state.org_info(user).await {
        let _ = tx.try_send(FromServer::Org(i));
    }
}

/// Esta conexão pediu para entrar na organização: recebe a aprovação ou a recusa.
async fn wait_approval(state: &State, conn: u64, tx: &mpsc::Sender<FromServer>, user: &str) {
    let mut w = state.waiting.lock().await;
    w.retain(|x| x.conn != conn);
    w.push(TechConn { conn, user: user.to_string(), tx: tx.clone() });
}

/// Uma ação do painel. `Ok(true)` = mudou algo (avisa todos os técnicos).
async fn manage(state: &Arc<State>, me: &str, me_name: &str, admin: bool, my_id: &str, m: Manage) -> Result<bool, String> {
    let need_admin = || if admin { Ok(()) } else { Err("só administradores podem fazer isso".to_string()) };
    let clean = |s: &str, max: usize| -> String { s.trim().chars().take(max).collect() };
    match m {
        Manage::Refresh => return Ok(false),
        Manage::CreateCompany { name } => {
            let name = clean(&name, 80);
            if name.is_empty() {
                return Err("dê um nome à empresa".into());
            }
            let mut g = state.gestao.lock().await;
            g.companies.push(CompanyRec { id: gestao::random_text(10), name, key: gestao::random_text(22), created: now_secs() });
            state.save_gestao(&g);
        }
        Manage::RenameCompany { id, name } => {
            let name = clean(&name, 80);
            let mut g = state.gestao.lock().await;
            let c = g.companies.iter_mut().find(|c| c.id == id).ok_or("empresa não encontrada")?;
            if name.is_empty() {
                return Err("dê um nome à empresa".into());
            }
            c.name = name;
            state.save_gestao(&g);
        }
        Manage::DeleteCompany { id } => {
            let mut g = state.gestao.lock().await;
            g.companies.retain(|c| c.id != id);
            for d in g.devices.values_mut() {
                if d.company.as_deref() == Some(id.as_str()) {
                    d.company = None;
                }
            }
            state.save_gestao(&g);
        }
        Manage::NewKey { id } => {
            let mut g = state.gestao.lock().await;
            let c = g.companies.iter_mut().find(|c| c.id == id).ok_or("empresa não encontrada")?;
            c.key = gestao::random_text(22);
            state.save_gestao(&g);
        }
        Manage::SetDevice { id, company, alias, notes } => {
            let mut g = state.gestao.lock().await;
            if let Some(c) = &company
                && !g.companies.iter().any(|x| x.id == *c)
            {
                return Err("empresa não encontrada".into());
            }
            let d = g.devices.entry(id).or_default();
            d.company = company;
            d.alias = clean(&alias, 80);
            d.notes = clean(&notes, 2000);
            state.save_gestao(&g);
        }
        Manage::ForgetDevice { id } => {
            {
                let mut g = state.gestao.lock().await;
                g.devices.remove(&id);
                state.save_gestao(&g);
            }
            state.known.lock().await.remove(&id);
            state.save_known().await;
        }
        Manage::CreateTech { user, name, password, admin: is_admin } => {
            need_admin()?;
            let user = gestao::norm_user(&user);
            if user.is_empty() || user.contains(char::is_whitespace) {
                return Err("usuário sem espaços".into());
            }
            if password.chars().count() < 8 {
                return Err("a senha precisa de 8 caracteres ou mais".into());
            }
            if state.gestao.lock().await.tech(&user).is_some() {
                return Err("já existe um técnico com esse usuário".into());
            }
            let hash = tokio::task::spawn_blocking(move || gestao::hash_password(&password)).await.map_err(|e| e.to_string())??;
            let mut g = state.gestao.lock().await;
            let name = if name.trim().is_empty() { user.clone() } else { clean(&name, 80) };
            g.techs.push(TechRec { user: user.clone(), name: name.clone(), hash, admin: is_admin, since: now_secs(), ..Default::default() });
            state.save_gestao(&g);
            drop(g);
            eprintln!("[técnico] {me} criou a conta {user}");
            state.log_org(serde_json::json!({"evento": "conta_criada", "usuario": user, "nome": name, "administrador": is_admin, "por": me})).await;
        }
        Manage::DeleteTech { user } => {
            need_admin()?;
            if user == me {
                return Err("você não pode remover a própria conta".into());
            }
            {
                let mut g = state.gestao.lock().await;
                g.techs.retain(|t| t.user != user);
                state.save_gestao(&g);
            }
            // Quem estava logado com essa conta sai na hora.
            let mut on = state.techs_online.lock().await;
            for t in on.iter().filter(|t| t.user == user) {
                let _ = t.tx.try_send(FromServer::Error { code: ErrorCode::Auth, message: "sua conta de técnico foi removida".into() });
            }
            on.retain(|t| t.user != user);
            drop(on);
            eprintln!("[técnico] {me} removeu a conta {user}");
            state.log_org(serde_json::json!({"evento": "conta_removida", "usuario": user, "por": me})).await;
        }
        Manage::SetPassword { user, password } => {
            // Trocar a própria senha exigiria a atual (quem achou o token não
            // pode tomar a conta); por enquanto, só um administrador troca a dos outros.
            if user == me {
                return Err("peça a outro administrador para trocar a sua senha".into());
            }
            need_admin()?;
            if password.chars().count() < 8 {
                return Err("a senha precisa de 8 caracteres ou mais".into());
            }
            let hash = tokio::task::spawn_blocking(move || gestao::hash_password(&password)).await.map_err(|e| e.to_string())??;
            let mut g = state.gestao.lock().await;
            let t = g.techs.iter_mut().find(|t| t.user == user).ok_or("técnico não encontrado")?;
            t.hash = hash;
            // Senha nova: as outras entradas dessa conta caem.
            t.tokens.clear();
            state.save_gestao(&g);
        }
        Manage::SetCa { public } => {
            need_admin()?;
            elo_proto::cert::key_from_hex(&public).ok_or("chave dos técnicos inválida")?;
            let mut g = state.gestao.lock().await;
            if g.ca != public {
                // Chave nova: as aprovações antigas não valem mais.
                g.ca = public.clone();
                for t in g.techs.iter_mut() {
                    for k in t.keys.iter_mut() {
                        k.cert.clear();
                    }
                }
                state.save_gestao(&g);
                eprintln!("[técnico] {me:?} criou a chave dos técnicos");
                // Computadores das empresas online já ficam sabendo (os de
                // convite antigo guardam a chave; os outros mantêm a do convite).
                let names: Vec<(String, String)> = g.devices.keys().filter_map(|id| g.company_of(id).and_then(|c| g.company_name(&c)).map(|n| (id.clone(), n))).collect();
                drop(g);
                let on = state.online.lock().await;
                for (id, name) in names {
                    for d in on.get(&id).into_iter().flatten() {
                        let _ = d.tx.try_send(FromServer::Company { name: name.clone(), ca: public.clone() });
                    }
                }
            }
        }
        Manage::Certify { user, cert } => {
            need_admin()?;
            let c = elo_proto::cert::SignedCert::from_text(&cert).ok_or("certificado inválido")?;
            let mut g = state.gestao.lock().await;
            let ca = elo_proto::cert::key_from_hex(&g.ca).ok_or("crie a chave dos técnicos antes de aprovar")?;
            if c.cert.user != user || !c.valid(&ca, now_secs()) {
                return Err("certificado não confere com a chave dos técnicos".into());
            }
            let key = elo_proto::cert::to_hex(&c.cert.key);
            let t = g.techs.iter_mut().find(|t| t.user == user).ok_or("técnico não encontrado")?;
            let k = t.keys.iter_mut().find(|k| k.key == key).ok_or("essa chave não é de nenhum app desse técnico")?;
            k.cert = cert;
            state.save_gestao(&g);
        }
        Manage::TakeRequest { device } => {
            let ok = state.help.lock().await.get_mut(&device).map(|r| r.taken_by = Some(me_name.to_string())).is_some();
            if !ok {
                return Err("esse pedido de ajuda não existe mais".into());
            }
            if let Some(d) = state.online.lock().await.get(&device).and_then(|v| v.last()) {
                let _ = d.tx.try_send(FromServer::HelpStatus { taken_by: Some(me_name.to_string()) });
            }
        }
        Manage::SetOrg { name, private } => {
            need_admin()?;
            let name = elo_proto::plain_text(&name, 80);
            // Ao fechar: quem já usava o servidor continua (os que o
            // administrador não reconhecer saem com "Tirar da lista").
            let mut keep: Vec<String> = state.known.lock().await.keys().cloned().collect();
            keep.push(my_id.to_string());
            let was = {
                let mut g = state.gestao.lock().await;
                let was = g.org.private;
                g.org.name = name.clone();
                if g.org.code.is_empty() {
                    g.org.code = gestao::org_code();
                }
                if private && !was {
                    for id in &keep {
                        g.devices.entry(id.clone()).or_default().admitted = true;
                    }
                }
                g.org.private = private;
                state.save_gestao(&g);
                was
            };
            if private != was {
                eprintln!("[organização] {me} {} o servidor", if private { "fechou" } else { "abriu" });
                let mut line = serde_json::json!({"evento": if private { "servidor_fechado" } else { "servidor_aberto" }, "organizacao": name, "por": me});
                if private {
                    line["computadores_mantidos"] = keep.len().into();
                }
                state.log_org(line).await;
            }
        }
        Manage::SetSso(c) => {
            need_admin()?;
            let mut c = elo_proto::ctrl::SsoConfig {
                issuer: c.issuer.trim().trim_end_matches('/').chars().take(300).collect(),
                client_id: c.client_id.trim().chars().take(300).collect(),
                client_secret: c.client_secret.trim().chars().take(300).collect(),
                domains: c.domains.iter().map(|d| d.trim().trim_start_matches('@').to_lowercase()).filter(|d| !d.is_empty() && d.contains('.')).take(20).collect(),
                label: elo_proto::plain_text(&c.label, 60),
                auto_approve: c.auto_approve,
                only_sso: c.only_sso,
            };
            if c.enabled() && c.auto_approve && c.domains.is_empty() {
                return Err("a entrada automática precisa de pelo menos um domínio de e-mail (sem domínio, qualquer conta do provedor entraria)".into());
            }
            if c.enabled() {
                // Confere já: endereço errado aparece agora, não no primeiro login.
                let st = state.clone();
                let issuer = c.issuer.clone();
                *st.oidc.lock().unwrap_or_else(|e| e.into_inner()) = None;
                tokio::task::spawn_blocking(move || provider(&st, &issuer)).await.map_err(|e| e.to_string())?.map_err(|e| format!("não consegui ler o provedor: {e}"))?;
            } else {
                c = elo_proto::ctrl::SsoConfig::default();
            }
            {
                let mut g = state.gestao.lock().await;
                g.org.sso = c.clone();
                state.save_gestao(&g);
            }
            eprintln!("[organização] {me} {} o login pela conta da organização", if c.enabled() { "configurou" } else { "desligou" });
            state.log_org(serde_json::json!({"evento": "sso_configurado", "emissor": c.issuer, "cliente": c.client_id, "dominios": c.domains, "aprovacao_automatica": c.auto_approve, "so_sso": c.only_sso, "por": me})).await;
        }
        Manage::NewOrgCode => {
            need_admin()?;
            {
                let mut g = state.gestao.lock().await;
                g.org.code = gestao::org_code();
                state.save_gestao(&g);
            }
            state.log_org(serde_json::json!({"evento": "codigo_trocado", "por": me})).await;
        }
        Manage::Approve { user, admin: as_admin } => {
            need_admin()?;
            let r = {
                let mut g = state.gestao.lock().await;
                let i = g.requests.iter().position(|r| r.user == user).ok_or("esse pedido não existe mais")?;
                if g.tech(&user).is_some() {
                    return Err("já existe uma conta com esse e-mail".into());
                }
                let r = g.requests.remove(i);
                let now = now_secs();
                let mut t = TechRec { user: r.user.clone(), name: r.name.clone(), hash: r.hash.clone(), admin: as_admin, tokens: vec![r.token.clone()], token_seen: HashMap::from([(r.token.clone(), now)]), email: r.email.clone(), phone: r.phone.clone(), approved_by: me.to_string(), since: now, sso_sub: r.sso_sub.clone(), ..Default::default() };
                t.note_key(&r.key, now);
                g.techs.push(t);
                state.save_gestao(&g);
                r
            };
            eprintln!("[organização] {me} aprovou {user}");
            state.log_org(serde_json::json!({"evento": "aprovado", "usuario": user, "nome": r.name, "email": r.email, "telefone": r.phone, "administrador": as_admin, "por": me})).await;
            // Quem está esperando já entra.
            let mut w = state.waiting.lock().await;
            for x in w.iter().filter(|x| x.user == user) {
                let _ = x.tx.try_send(FromServer::Approved);
            }
            w.retain(|x| x.user != user);
        }
        Manage::Reject { user } => {
            need_admin()?;
            let r = {
                let mut g = state.gestao.lock().await;
                let i = g.requests.iter().position(|r| r.user == user).ok_or("esse pedido não existe mais")?;
                let r = g.requests.remove(i);
                state.save_gestao(&g);
                r
            };
            eprintln!("[organização] {me} recusou {user}");
            state.log_org(serde_json::json!({"evento": "recusado", "usuario": user, "nome": r.name, "email": r.email, "por": me})).await;
            let mut w = state.waiting.lock().await;
            for x in w.iter().filter(|x| x.user == user) {
                let _ = x.tx.try_send(FromServer::Error { code: ErrorCode::Auth, message: "seu pedido para entrar na organização foi recusado".into() });
            }
            w.retain(|x| x.user != user);
        }
    }
    Ok(true)
}

/// Repassa bytes nos dois sentidos até um dos lados fechar ou falhar.
/// Devolve o volume de cada sentido (contado mesmo quando termina com erro,
/// que é o normal ao fechar uma sessão).
///
/// Quando um lado fecha, o outro ganha até 2 s para ler o que já chegou (ex.:
/// o `Bye` de quem fechou). Se a escrita falhar, a leitura continua e descarta,
/// para quem ainda está mandando não levar "broken pipe" antes de ler o aviso.
async fn relay(a: BoxStream, b: BoxStream) -> (u64, u64) {
    async fn pipe(mut r: impl AsyncRead + Unpin, mut w: impl AsyncWrite + Unpin, n: &mut u64) {
        let mut buf = vec![0u8; 32 * 1024];
        let mut open = true;
        loop {
            let k = match tokio::time::timeout(RELAY_IDLE, r.read(&mut buf)).await {
                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                Ok(Ok(k)) => k,
            };
            if open {
                if w.write_all(&buf[..k]).await.is_err() || w.flush().await.is_err() {
                    open = false;
                    continue;
                }
                *n += k as u64;
            }
        }
        if open {
            let _ = w.shutdown().await;
        }
    }
    let (ar, aw) = tokio::io::split(a);
    let (br, bw) = tokio::io::split(b);
    let (mut up, mut down) = (0u64, 0u64);
    {
        let fa = pipe(ar, bw, &mut up);
        let fb = pipe(br, aw, &mut down);
        tokio::pin!(fa, fb);
        let grace = Duration::from_secs(2);
        tokio::select! {
            _ = &mut fa => { let _ = tokio::time::timeout(grace, &mut fb).await; }
            _ = &mut fb => { let _ = tokio::time::timeout(grace, &mut fa).await; }
        }
    }
    (up, down)
}

/// Pareamento: o primeiro a chegar espera; o segundo entrega seu stream e o
/// primeiro faz o relay entre os dois.
async fn join(state: Arc<State>, mut s: BoxStream, session: u64, secret: [u8; 16], host: bool) {
    enum Step {
        Expired,
        /// Já há alguém do mesmo lado esperando (pedido repetido).
        Duplicate,
        /// Segundo a chegar: entrega o stream a quem espera.
        Second(oneshot::Sender<BoxStream>),
        /// Primeiro a chegar: espera o outro e faz o relay.
        First(oneshot::Receiver<BoxStream>, (String, String, Option<String>)),
    }
    // Verificar e registrar a espera na mesma trava: se os dois lados chegam
    // juntos, um deles é sempre o segundo (antes, os dois podiam se achar o
    // primeiro, e um sobrescrevia a espera do outro).
    let step = {
        let mut p = state.pending.lock().await;
        match p.get_mut(&session) {
            Some(pd) if pd.secret == secret && pd.created.elapsed() <= Duration::from_secs(120) => match pd.waiting.take() {
                Some((was_host, tx)) if was_host != host => {
                    p.remove(&session);
                    Step::Second(tx)
                }
                Some(w) => {
                    pd.waiting = Some(w);
                    Step::Duplicate
                }
                None => {
                    let (tx, rx) = oneshot::channel();
                    pd.waiting = Some((host, tx));
                    Step::First(rx, (pd.host_id.clone(), pd.viewer_id.clone(), pd.tech.clone()))
                }
            },
            _ => Step::Expired,
        }
    };
    match step {
        Step::Expired | Step::Duplicate => {
            let _ = write_msg(&mut s, &FromServer::Error { code: ErrorCode::Expired, message: "sessão expirada".into() }).await;
        }
        Step::Second(tx) => {
            let _ = tx.send(s);
        }
        Step::First(rx, ids) => {
            let Ok(Ok(mut other)) = tokio::time::timeout(Duration::from_secs(120), rx).await else {
                let _ = write_msg(&mut s, &FromServer::Error { code: ErrorCode::Expired, message: "o outro lado não entrou".into() }).await;
                state.pending.lock().await.remove(&session);
                return;
            };
            if write_msg(&mut s, &FromServer::Paired).await.is_err() || write_msg(&mut other, &FromServer::Paired).await.is_err() {
                return;
            }
            let start = now_secs();
            eprintln!("[=] sessão {session:x}: {} ← {}", ids.0, ids.1);
            state.active.lock().await.insert(session, (ids.0.clone(), ids.1.clone(), start));
            let (a, b) = relay(s, other).await;
            state.active.lock().await.remove(&session);
            eprintln!("[x] sessão {session:x}: {} bytes", a + b);
            let mut line = serde_json::json!({"sessao": format!("{session:x}"), "anfitriao": ids.0, "visualizador": ids.1, "inicio": start, "fim": now_secs(), "bytes": a + b});
            // Quem acessou, para o registro: nome e IP do computador de quem
            // pediu e, se foi um técnico, o nome e o contato da conta.
            if let Some(k) = state.known.lock().await.get(&ids.1) {
                line["nome_visualizador"] = k.name.clone().into();
                line["ip_visualizador"] = k.ip.clone().into();
            }
            if let Some(t) = ids.2 {
                if let Some(r) = state.gestao.lock().await.tech(&t) {
                    line["tecnico_nome"] = r.name.clone().into();
                    if !r.email.is_empty() {
                        line["tecnico_email"] = r.email.clone().into();
                    }
                }
                line["tecnico"] = t.into();
            }
            state.log_session(line).await;
        }
    }
}

/// Decide entre WebSocket ("GET " no começo) e o protocolo direto (que começa
/// com o tamanho do quadro: "GET " daria um quadro maior que o limite).
async fn handle(state: Arc<State>, s: BoxStream, peer: SocketAddr, tls: bool) {
    use tokio::io::AsyncBufReadExt;
    let mut s = tokio::io::BufReader::with_capacity(16 * 1024, s);
    let (is_http, is_ws) = match tokio::time::timeout(Duration::from_secs(15), s.fill_buf()).await {
        Ok(Ok(b)) if !b.is_empty() => (painel::is_http(b), b.starts_with(b"GET ")),
        _ => return,
    };
    if is_http {
        painel::serve(state, s, peer, tls).await;
    } else if is_ws {
        websocket(state, s, peer).await;
    } else {
        dispatch(state, Box::new(s), peer).await;
    }
}

/// IP real do cliente atrás do proxy (só confiável quando o proxy é local).
fn forwarded_ip(req: &tokio_tungstenite::tungstenite::handshake::server::Request) -> Option<std::net::IpAddr> {
    let h = req.headers();
    let v = h.get("cf-connecting-ip").or_else(|| h.get("x-forwarded-for"))?.to_str().ok()?;
    v.split(',').next()?.trim().parse().ok()
}

/// Aceita o WebSocket e liga as mensagens binárias a um fluxo de bytes comum,
/// que segue pelo mesmo caminho do protocolo direto.
// O tipo de erro do callback é o do tungstenite (resposta HTTP inteira).
#[allow(clippy::result_large_err)]
async fn websocket(state: Arc<State>, s: tokio::io::BufReader<BoxStream>, peer: SocketAddr) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let mut real = peer;
    // Só o próprio computador ou um proxy configurado informam o IP real:
    // antes, qualquer IP privado podia forjar o cabeçalho e zerar os limites.
    let trusted = state.trusted(peer.ip());
    let cb = |req: &tokio_tungstenite::tungstenite::handshake::server::Request, resp| {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !trusted && forwarded_ip(req).is_some() && !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("aviso: {} mandou o IP real do cliente, mas não é um proxy confiável; o cabeçalho foi ignorado. Se for o seu cloudflared, inicie com --proxy-confiavel {}", peer.ip(), peer.ip());
        }
        if trusted
            && let Some(ip) = forwarded_ip(req)
        {
            real = SocketAddr::new(ip, 0);
        }
        Ok(resp)
    };
    let Ok(Ok(ws)) = tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::accept_hdr_async(s, cb)).await else { return };
    let (mine, theirs) = tokio::io::duplex(256 * 1024);
    let pump = async move {
        let (mut sink, mut stream) = ws.split();
        let (mut rd, mut wr) = tokio::io::split(theirs);
        let to_ws = async {
            let mut buf = vec![0u8; 64 * 1024];
            // Ping periódico: proxies (Cloudflare) fecham WebSockets parados.
            let mut tick = tokio::time::interval(Duration::from_secs(30));
            tick.tick().await;
            loop {
                tokio::select! {
                    r = rd.read(&mut buf) => match r {
                        Ok(0) | Err(_) => break,
                        Ok(n) => if sink.send(Message::binary(buf[..n].to_vec())).await.is_err() { break },
                    },
                    _ = tick.tick() => if sink.send(Message::Ping(Vec::new().into())).await.is_err() { break },
                }
            }
            let _ = sink.close().await;
        };
        let from_ws = async {
            while let Some(Ok(m)) = stream.next().await {
                match m {
                    Message::Binary(b) => {
                        if wr.write_all(&b).await.is_err() {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        };
        // Um lado terminou: descarta tudo, e o outro lado vê o fim da conexão.
        tokio::select! {
            _ = to_ws => {}
            _ = from_ws => {}
        }
    };
    let pump = tokio::spawn(pump);
    dispatch(state, Box::new(mine), real).await;
    // `mine` foi descartado: o pump termina sozinho ao ler o fim.
    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;
}

async fn dispatch(state: Arc<State>, mut s: BoxStream, peer: SocketAddr) {
    let Ok(Ok(first)) = tokio::time::timeout(Duration::from_secs(15), read_frame(&mut s)).await else { return };
    let Ok(msg) = postcard::from_bytes::<ToServer>(&first) else { return };
    match msg {
        ToServer::Hello { token, name, os, version, mac } => control(state, s, peer, token, name, os, version, mac).await,
        ToServer::Join { session, secret, host } => join(state, s, session, secret, host).await,
        _ => {
            let _ = write_msg(&mut s, &FromServer::Error { code: ErrorCode::BadRequest, message: "comece com Hello ou Join".into() }).await;
        }
    }
}

/// Como o servidor fala TLS com os apps.
#[derive(Debug, Clone)]
pub enum Tls {
    /// Sem TLS (só para testes).
    Off,
    /// Certificado autoassinado persistente em `data` (os apps fixam a impressão digital).
    SelfSigned,
    /// Certificado público (PEM).
    Files { cert: PathBuf, key: PathBuf },
}

#[derive(Debug, Clone)]
pub struct Config {
    /// "ip:porta" para escutar.
    pub listen: String,
    /// Pasta de dados (IDs, sessões, certificado autoassinado).
    pub data: PathBuf,
    pub tls: Tls,
    /// Dias que o histórico de sessões (`sessoes.jsonl`) é guardado; 0 = para sempre.
    pub retention_days: u32,
    /// Proxies que podem falar sem TLS e informar o IP real do cliente
    /// ("10.0.0.5" ou "172.16.0.0/12"). O próprio computador sempre pode.
    pub trusted_proxies: Vec<String>,
    /// Como o servidor se atualiza (verificação de versão nova e painel).
    pub update: UpdateMode,
}

/// Impressão digital SHA-256 (hex) de um certificado DER.
pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|b| format!("{b:02x}")).collect()
}

/// Impressão digital do certificado autoassinado já gravado em `data`, se houver.
pub fn self_signed_fingerprint(data: &Path) -> Option<String> {
    let f = std::fs::File::open(data.join("cert.pem")).ok()?;
    let cert = rustls_pemfile::certs(&mut std::io::BufReader::new(f)).filter_map(|x| x.ok()).next()?;
    Some(fingerprint(cert.as_ref()))
}

fn load_pem(cert: &Path, key: &Path) -> std::io::Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let ctx = |what: &str, p: &Path, e: std::io::Error| std::io::Error::new(e.kind(), format!("{what} {}: {e}", p.display()));
    let certs: Vec<_> = rustls_pemfile::certs(&mut std::io::BufReader::new(std::fs::File::open(cert).map_err(|e| ctx("certificado", cert, e))?)).filter_map(|x| x.ok()).collect();
    if certs.is_empty() {
        return Err(std::io::Error::other(format!("nenhum certificado em {}", cert.display())));
    }
    let key = rustls_pemfile::private_key(&mut std::io::BufReader::new(std::fs::File::open(key).map_err(|e| ctx("chave", key, e))?))
        .ok()
        .flatten()
        .ok_or_else(|| std::io::Error::other(format!("nenhuma chave privada em {}", key.display())))?;
    Ok((certs, key))
}

/// Monta o TLS. Devolve também a impressão digital (só para autoassinado).
fn tls_config(cfg: &Config) -> std::io::Result<Option<(Arc<rustls::ServerConfig>, Option<String>)>> {
    let (certs, key, fp) = match &cfg.tls {
        Tls::Off => return Ok(None),
        Tls::Files { cert, key } => {
            let (c, k) = load_pem(cert, key)?;
            (c, k, None)
        }
        Tls::SelfSigned => {
            let cp = cfg.data.join("cert.pem");
            let kp = cfg.data.join("key.pem");
            if !cp.exists() || !kp.exists() {
                let ck = rcgen::generate_simple_self_signed(vec!["elo".into(), "localhost".into()]).map_err(std::io::Error::other)?;
                std::fs::write(&cp, ck.cert.pem())?;
                // A chave nasce só para o dono (antes ficava aberta por um instante).
                if !gestao::write_private(&kp, ck.key_pair.serialize_pem().as_bytes()) {
                    return Err(std::io::Error::other(format!("não foi possível gravar {}", kp.display())));
                }
            }
            let (c, k) = load_pem(&cp, &kp)?;
            let fp = fingerprint(c[0].as_ref());
            (c, k, Some(fp))
        }
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(std::io::Error::other)?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(std::io::Error::other)?;
    Ok(Some((Arc::new(tls), fp)))
}

fn sso_label(c: &elo_proto::ctrl::SsoConfig) -> String {
    if c.label.trim().is_empty() { "Entrar com a conta da organização".into() } else { c.label.trim().to_string() }
}

/// Provedor do login da organização: o guardado ou uma descoberta nova (bloqueia).
fn provider(state: &State, issuer: &str) -> Result<oidc::Provider, String> {
    let mut cache = state.oidc.lock().unwrap_or_else(|e| e.into_inner());
    match cache.as_ref() {
        Some(p) if p.issuer.trim_end_matches('/') == issuer.trim().trim_end_matches('/') && !p.stale() => Ok(p.clone()),
        _ => {
            let p = oidc::discover(issuer)?;
            *cache = Some(p.clone());
            Ok(p)
        }
    }
}

/// Confere o token de identidade (bloqueia: busca chaves novas se o provedor trocou).
fn check_id_token(state: &State, cfg: &elo_proto::ctrl::SsoConfig, token: &str, nonce: &str) -> Result<oidc::Identity, String> {
    let mut p = provider(state, &cfg.issuer)?;
    if let Some(kid) = oidc::key_id(token).filter(|k| !k.is_empty() && !p.has_key(k)) {
        p.refresh_keys()?;
        if p.has_key(&kid) {
            *state.oidc.lock().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
        }
    }
    oidc::verify(token, &p, cfg.client_id.trim(), nonce, &cfg.domains, now_secs())
}

/// Entrada nova (token) na conta `user`, anotando a chave do app.
fn new_entry(g: &mut Gestao, user: &str, key: &str) -> Option<(String, String, bool, String)> {
    let token = gestao::random_text(32);
    let now = now_secs();
    let t = g.techs.iter_mut().find(|t| t.user == user)?;
    let h = gestao::token_hash(&token);
    t.tokens.push(h.clone());
    t.token_seen.insert(h, now);
    let n = t.tokens.len();
    if n > 20 {
        t.tokens.drain(..n - 20);
    }
    t.prune_tokens(now);
    t.note_key(key, now);
    Some((t.user.clone(), t.name.clone(), t.admin, token))
}

/// Recursos anunciados no `Welcome`, mais a versão e o endereço do código
/// deste servidor (AGPL, seção 13: quem usa pela rede tem direito ao código).
/// Apps antigos só procuram os recursos que conhecem e ignoram o resto.
fn server_features(org: &gestao::OrgRec) -> Vec<String> {
    let mut f: Vec<String> = elo_proto::ctrl::SERVER_FEATURES.iter().map(|s| s.to_string()).collect();
    if !org.name.is_empty() {
        f.push(format!("{}{}", elo_proto::ctrl::FEATURE_ORG, org.name));
    }
    if org.private {
        f.push(elo_proto::ctrl::FEATURE_PRIVATE.to_string());
    }
    if org.sso.enabled() {
        f.push(format!("{}{}", elo_proto::ctrl::FEATURE_SSO, sso_label(&org.sso)));
    }
    f.push(format!("{}elo-server {}", elo_proto::ctrl::FEATURE_VERSION, elo_proto::build::describe(env!("CARGO_PKG_VERSION"))));
    f.push(format!("{}{}", elo_proto::ctrl::FEATURE_SOURCE, elo_proto::build::source_url()));
    f
}

/// Servidor já escutando na porta, pronto para [`Server::run`].
pub struct Server {
    listener: TcpListener,
    tls: Option<tokio_rustls::TlsAcceptor>,
    state: Arc<State>,
    /// Endereço em que está escutando (útil com porta 0).
    pub local_addr: SocketAddr,
    /// Impressão digital do certificado autoassinado (para os apps fixarem).
    pub fingerprint: Option<String>,
}

impl Server {
    /// Prepara a pasta de dados, o TLS e abre a porta.
    pub async fn bind(cfg: Config) -> std::io::Result<Server> {
        std::fs::create_dir_all(&cfg.data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&cfg.data, std::fs::Permissions::from_mode(0o700));
        }
        let mut proxies = Vec::new();
        for p in &cfg.trusted_proxies {
            proxies.push(parse_net(p).ok_or_else(|| std::io::Error::other(format!("proxy confiável inválido: {p} (use um IP ou uma rede como 172.16.0.0/12)")))?);
        }
        // Arquivo ilegível impede a subida: começar vazio apagaria os IDs e as empresas.
        let ids: HashMap<String, String> = gestao::load_json(&cfg.data.join("ids.json"))?;
        let tls_label = match cfg.tls {
            Tls::Off => "desligado",
            Tls::SelfSigned => "autoassinado",
            Tls::Files { .. } => "certificado",
        };
        let (tls, fingerprint) = match tls_config(&cfg)? {
            Some((t, fp)) => (Some(tokio_rustls::TlsAcceptor::from(t)), fp),
            None => (None, None),
        };
        let listener = TcpListener::bind(&cfg.listen).await.map_err(|e| std::io::Error::new(e.kind(), format!("porta {}: {e}", cfg.listen)))?;
        let local_addr = listener.local_addr()?;
        prune_log(&cfg.data, cfg.retention_days);
        let known: HashMap<String, Known> = gestao::load_json(&cfg.data.join("dispositivos.json"))?;
        let gestao = Gestao::load(&cfg.data)?;
        // Sem técnicos: código de primeiro acesso para criar o administrador.
        let setup = if gestao.techs.is_empty() {
            let code = gestao::setup_code();
            gestao::write_setup_file(&cfg.data, &code);
            // O código não vai para os registros (outros usuários podem lê-los).
            eprintln!("Primeiro acesso: no app do Elo, em Configurações → Conta de técnico, crie o administrador com o código que está em {}", cfg.data.join("primeiro-acesso.txt").display());
            Some(code)
        } else {
            gestao::remove_setup_file(&cfg.data);
            None
        };
        let info = ServerInfo { listen: cfg.listen.clone(), tls: tls_label, fingerprint: fingerprint.clone(), started: now_secs(), update: cfg.update };
        let state = Arc::new(State {
            data: cfg.data,
            ids: Mutex::new(ids),
            online: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            limits: Mutex::new(Limits::default()),
            active: Mutex::new(HashMap::new()),
            known: Mutex::new(known),
            retention_days: std::sync::atomic::AtomicU32::new(cfg.retention_days),
            gestao: Mutex::new(gestao),
            setup: Mutex::new(setup),
            help: Mutex::new(HashMap::new()),
            techs_online: Mutex::new(Vec::new()),
            waiting: Mutex::new(Vec::new()),
            oidc: std::sync::Mutex::new(None),
            support: Mutex::new(HashMap::new()),
            tech_codes: Mutex::new(HashMap::new()),
            proxies,
            conns: std::sync::Mutex::new(HashMap::new()),
            notify_queued: std::sync::atomic::AtomicBool::new(false),
            info,
            update: std::sync::Mutex::new(atualizacao::Status::default()),
            panel: std::sync::Mutex::new(HashMap::new()),
        });
        Ok(Server { listener, tls, state, local_addr, fingerprint })
    }

    pub fn tls(&self) -> bool {
        self.tls.is_some()
    }

    /// Atende conexões até a future ser descartada.
    pub async fn run(self) -> std::io::Result<()> {
        let Server { listener, tls, state, .. } = self;
        // Limpeza de convites expirados.
        let st = state.clone();
        let cleanup = tokio::spawn(async move {
            let mut last_prune = Instant::now();
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                // Retenção do histórico: uma vez por hora.
                if last_prune.elapsed() > Duration::from_secs(3600) {
                    last_prune = Instant::now();
                    let (data, days) = (st.data.clone(), st.retention_days.load(std::sync::atomic::Ordering::Relaxed));
                    let _ = tokio::task::spawn_blocking(move || prune_log(&data, days)).await;
                    st.expire_ids().await;
                }
                st.pending.lock().await.retain(|_, p| p.created.elapsed() < Duration::from_secs(150));
                // Janelas de até um dia (IDs novos por IP): só some quando a mais longa passou.
                st.limits.lock().await.hits.retain(|_, v| v.last().is_some_and(|t| t.elapsed() < Duration::from_secs(24 * 3600)));
            }
        });
        // Para a limpeza quando o servidor é descartado.
        struct Abort(tokio::task::JoinHandle<()>);
        impl Drop for Abort {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _cleanup = Abort(cleanup);
        let _updates = state.info.update.checks().then(|| Abort(tokio::spawn(update_loop(state.clone()))));
        loop {
            let (sock, peer) = match listener.accept().await {
                Ok(x) => x,
                // Erros passageiros (ex.: limite de arquivos abertos) não derrubam o servidor.
                Err(e) => {
                    eprintln!("aceitar conexão: {e}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                }
            };
            let _ = sock.set_nodelay(true);
            // Sem limite, milhares de conexões paradas esgotavam os descritores.
            let Some(slot) = state.slot(peer.ip()) else { continue };
            let state = state.clone();
            let tls = tls.clone();
            tokio::spawn(async move {
                let _slot = slot;
                let mut over_tls = false;
                let s: BoxStream = match tls {
                    Some(acc) => {
                        // TLS começa com 0x16 (handshake). Sem TLS, só do próprio
                        // computador (proxy local como o cloudflared).
                        let mut b = [0u8; 1];
                        let is_tls = matches!(tokio::time::timeout(Duration::from_secs(10), sock.peek(&mut b)).await, Ok(Ok(1))) && b[0] == 0x16;
                        if is_tls {
                            over_tls = true;
                            match tokio::time::timeout(Duration::from_secs(10), acc.accept(sock)).await {
                                Ok(Ok(t)) => Box::new(t),
                                _ => return,
                            }
                        } else if state.trusted(peer.ip()) {
                            Box::new(sock)
                        } else {
                            return;
                        }
                    }
                    // Sem TLS (`--no-tls`): senhas e tokens iriam abertos pela rede.
                    None if state.trusted(peer.ip()) => Box::new(sock),
                    None => return,
                };
                handle(state, s, peer, over_tls).await;
            });
        }
    }
}

/// Verifica versão nova de 6 em 6 horas (a primeira, um minuto depois de
/// subir). No contêiner (`--atualizacao reiniciar`), sai quando não há
/// sessões para o orquestrador subir a imagem nova.
async fn update_loop(state: Arc<State>) {
    tokio::time::sleep(Duration::from_secs(60)).await;
    loop {
        let s = tokio::task::spawn_blocking(atualizacao::check).await.unwrap_or_default();
        if let Some(e) = &s.erro {
            eprintln!("[atualização] não foi possível verificar: {e}");
        }
        let available = s.disponivel.clone();
        *state.update.lock().unwrap_or_else(|e| e.into_inner()) = s;
        let mut wait = Duration::from_secs(6 * 3600);
        if let Some(v) = available {
            eprintln!("[atualização] versão {v} disponível (esta é {})", atualizacao::CURRENT);
            if state.info.update == UpdateMode::Restart && !recently_restarted_for(&state.data, &v) {
                if state.active.lock().await.is_empty() {
                    restart_for_update(state.clone(), v);
                } else {
                    // Espera as sessões acabarem.
                    wait = Duration::from_secs(600);
                }
            }
        }
        tokio::time::sleep(wait).await;
    }
}

/// Já reiniciou para esta versão há pouco (a imagem nova pode ainda não
/// estar no registro: não reinicia em laço).
fn recently_restarted_for(data: &Path, version: &str) -> bool {
    let p = data.join(atualizacao::RESTART_FILE);
    let same = std::fs::read_to_string(&p).is_ok_and(|v| v.trim() == version);
    let recent = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d < Duration::from_secs(6 * 3600));
    same && recent
}

/// Sai do processo (o orquestrador reinicia o contêiner com a imagem nova).
fn restart_for_update(state: Arc<State>, version: String) {
    let _ = std::fs::write(state.data.join(atualizacao::RESTART_FILE), version.as_bytes());
    eprintln!("[atualização] saindo para atualizar para {version}");
    tokio::spawn(async move {
        // Dá tempo de a resposta do painel sair.
        tokio::time::sleep(Duration::from_secs(1)).await;
        std::process::exit(0);
    });
}

/// Computador conectado ao servidor agora.
#[derive(Debug, Clone)]
pub struct OnlineDevice {
    pub id: String,
    pub name: String,
    pub os: String,
    pub ip: String,
    /// Conectado desde (segundos desde 1970).
    pub since: u64,
}

/// Sessão em andamento (`end == 0`) ou do histórico.
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub host_id: String,
    pub host_name: String,
    pub viewer_id: String,
    pub viewer_name: String,
    pub start: u64,
    pub end: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub online: Vec<OnlineDevice>,
    pub active: Vec<SessionInfo>,
    /// Mais recentes primeiro (até 50).
    pub recent: Vec<SessionInfo>,
    pub retention_days: u32,
}

/// Servidor rodando numa thread própria (para apps sem tokio, como o Elo).
/// Para ao ser descartado.
pub struct Background {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
    state: Arc<State>,
    pub local_addr: SocketAddr,
    pub fingerprint: Option<String>,
}

impl Background {
    /// Sobe o servidor e espera a porta abrir (erros de porta em uso aparecem aqui).
    pub fn start(cfg: Config) -> std::io::Result<Background> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<std::io::Result<(SocketAddr, Option<String>, Arc<State>)>>();
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new().name("elo-servidor".into()).spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("elo-servidor-rt").enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            rt.block_on(async move {
                let server = match Server::bind(cfg).await {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok((server.local_addr, server.fingerprint.clone(), server.state.clone())));
                tokio::select! {
                    r = server.run() => if let Err(e) = r { eprintln!("servidor local parou: {e}") },
                    _ = stop_rx => {}
                }
            });
            // Derruba as conexões e sessões ainda abertas.
            rt.shutdown_timeout(Duration::from_secs(2));
        })?;
        match ready_rx.recv() {
            Ok(Ok((local_addr, fingerprint, state))) => Ok(Background { stop: Some(stop_tx), thread: Some(thread), state, local_addr, fingerprint }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(std::io::Error::other("o servidor local não iniciou"))
            }
        }
    }

    /// Código de primeiro acesso, enquanto o servidor não tem técnicos.
    pub fn setup_code(&self) -> Option<String> {
        self.state.setup.blocking_lock().clone()
    }

    /// Ainda rodando (falso se a thread terminou por erro).
    pub fn running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Muda o prazo do histórico (vale na próxima limpeza, de hora em hora, e já limpa agora).
    pub fn set_retention_days(&self, days: u32) {
        self.state.retention_days.store(days, std::sync::atomic::Ordering::Relaxed);
        prune_log(&self.state.data, days);
    }

    /// Fotografia do servidor para o painel: quem está online, sessões em
    /// andamento e as últimas do histórico. Não chame de dentro do tokio.
    pub fn stats(&self) -> Stats {
        let st = &self.state;
        let names = st.known.blocking_lock().clone();
        let name = |id: &str| names.get(id).map(|x| x.name.clone()).unwrap_or_default();
        let mut online: Vec<OnlineDevice> = st.online.blocking_lock().iter().filter_map(|(id, v)| v.last().map(|d| OnlineDevice { id: id.clone(), name: d.name.clone(), os: d.os.clone(), ip: d.ip.clone(), since: d.since })).collect();
        online.sort_by_key(|d| d.name.to_lowercase());
        let mut active: Vec<SessionInfo> = st.active.blocking_lock().values().map(|(h, v, start)| SessionInfo { host_id: h.clone(), host_name: name(h), viewer_id: v.clone(), viewer_name: name(v), start: *start, end: 0, bytes: 0 }).collect();
        active.sort_by_key(|s| std::cmp::Reverse(s.start));
        let text = std::fs::read_to_string(st.data.join("sessoes.jsonl")).unwrap_or_default();
        let recent: Vec<SessionInfo> = text
            .lines()
            .rev()
            .take(50)
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .map(|v| {
                let h = v["anfitriao"].as_str().unwrap_or_default().to_string();
                let w = v["visualizador"].as_str().unwrap_or_default().to_string();
                SessionInfo { host_name: name(&h), viewer_name: name(&w), host_id: h, viewer_id: w, start: v["inicio"].as_u64().unwrap_or(0), end: v["fim"].as_u64().unwrap_or(0), bytes: v["bytes"].as_u64().unwrap_or(0) }
            })
            .collect();
        Stats { online, active, recent, retention_days: st.retention_days.load(std::sync::atomic::Ordering::Relaxed) }
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        // Espera liberar a porta (para religar na mesma porta logo em seguida).
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
