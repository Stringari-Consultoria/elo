// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Ponta a ponta: servidor real (sem TLS), anfitrião e visualizador pelo relay.
//! A captura usa o X11 de `DISPLAY`; sem tela, o teste é pulado.

use std::process::{Child, Command};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use elo_core::client::{self, Event};
use elo_core::net::ServerCfg;
use elo_core::session::{self, HostEvent, HostOptions, Remote, ViewerEvent};

/// Reinício de mentira: marca que foi pedido (o teste não reinicia a máquina).
static REINICIOS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
fn restart_simulado() -> Result<(), String> {
    REINICIOS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// Terminal de mentira: conta os pedidos (o teste não abre janelas).
static TERMINAIS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
fn terminal_simulado() -> Result<(), String> {
    TERMINAIS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// Testes com tela: só no X11 de teste (`DISPLAY`) ou dentro de um GNOME de
/// teste. Numa sessão Wayland de verdade, o anfitrião usaria a tela real
/// (captura e mouse), então o teste é pulado.
fn test_screen() -> bool {
    if std::env::var("DISPLAY").is_err() {
        eprintln!("sem DISPLAY: parte com tela pulada");
        return false;
    }
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t.eq_ignore_ascii_case("wayland")) && std::env::var("ELO_E2E_GNOME").is_err() {
        eprintln!("sessão Wayland real: parte com tela pulada (rode com XDG_SESSION_TYPE=x11 e um DISPLAY de teste)");
        return false;
    }
    true
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn wait<T>(rx: &std::sync::mpsc::Receiver<T>, secs: u64, mut f: impl FnMut(&T) -> bool) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(100))
            && f(&e)
        {
            return Some(e);
        }
    }
    None
}

/// Lê um arquivo que o servidor grava em segundo plano, esperando ele
/// aparecer (no Windows do CI, uma espera fixa às vezes não bastava).
fn read_file(path: &std::path::Path) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        match std::fs::read_to_string(path) {
            Ok(s) if !s.is_empty() => return s,
            r if Instant::now() >= end => return r.unwrap(),
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Conexão de controle crua, sem TLS: `Hello` com o nome dado.
fn raw_hello(port: u16, token: u8, name: &str) -> std::net::TcpStream {
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let hello = elo_proto::ctrl::ToServer::Hello { token: [token; 32], name: name.into(), os: "Linux".into(), version: elo_proto::PROTOCOL_VERSION, mac: String::new() };
    elo_proto::frame::send(&mut c, &hello).unwrap();
    c
}

#[test]
fn flood_of_control_messages_loses_the_connection() {
    let port = 29000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-inundacao-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _srv = Server(Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(500));
    // Nome enorme com quebra de linha: guardado curto e sem o controle.
    let enorme = format!("a\nb{}", "x".repeat(60_000));
    let mut c = raw_hello(port, 9, &enorme);
    std::thread::sleep(Duration::from_millis(300));
    let saved = read_file(&dir.join("dispositivos.json"));
    assert!(saved.len() < 2000 && !saved.contains("a\\nb"), "{}", &saved[..saved.len().min(200)]);
    // Manda sem ler as respostas: o servidor corta em vez de acumular.
    c.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut cut = false;
    for _ in 0..50_000 {
        if elo_proto::frame::send(&mut c, &elo_proto::ctrl::ToServer::Ping).is_err() {
            cut = true;
            break;
        }
    }
    assert!(cut, "o servidor continuou aceitando a inundação");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_through_relay() {
    if !test_screen() {
        return;
    }
    // Os dois lados no mesmo computador: sem som (faria eco).
    session::AUDIO_ON_START.store(false, std::sync::atomic::Ordering::Relaxed);
    let port = 22000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-{port}"));
    let _srv = Server(Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(500));
    let cfg = ServerCfg { address: format!("127.0.0.1:{port}"), tls: false, pin: String::new() };
    let host = client::start(cfg.clone(), [1u8; 32], "Anfitrião".into());
    let viewer = client::start(cfg.clone(), [2u8; 32], "Visualizador".into());
    let Some(Event::Online { id: host_id }) = wait(&host.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("anfitrião offline") };
    let Some(Event::Online { id: viewer_id }) = wait(&viewer.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("visualizador offline") };
    assert_eq!(host_id.len(), 9);
    // ID estável para o mesmo segredo.
    let again = client::start(cfg.clone(), [1u8; 32], "Anfitrião".into());
    let Some(Event::Online { id: same }) = wait(&again.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!() };
    assert_eq!(same, host_id);
    again.tx.send(client::Command::Quit).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    for (pw, ok) in [("errada", false), ("s3nha-temp", true)] {
        viewer.tx.send(client::Command::Connect { target: host_id.clone() }).unwrap();
        let Some(Event::SessionReady { session: vs, secret: vsec, .. }) = wait(&viewer.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
        // O convite chega ao anfitrião (pode ter ido para a conexão mais recente).
        let inc = wait(&host.rx, 5, |e| matches!(e, Event::Incoming { .. }));
        let (hs, hsec, from) = match inc {
            Some(Event::Incoming { session, secret, from_id, .. }) => (session, secret, from_id),
            _ => panic!("convite não chegou"),
        };
        assert_eq!(hs, vs);
        assert_eq!(from, viewer_id);
        let (htx, hrx) = channel();
        let opt = HostOptions { passwords: vec!["s3nha-temp".into()], name: "Anfitrião".into(), downloads: dir.join("recebidos"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: true, id: host_id.clone(), tech_ca: None, support_code: String::new(), support_tech: String::new(), techs_direct: false, file_roots: Vec::new() };
        let hh = session::host(cfg.clone(), hs, hsec, from.clone(), "Visualizador".into(), opt, htx);
        let remote = Arc::new(Mutex::new(Remote::default()));
        let (vtx, vrx) = channel();
        let vh = session::viewer(cfg.clone(), vs, vsec, pw.into(), viewer_id.clone(), "Visualizador".into(), dir.join("baixados"), remote.clone(), vtx, host_id.clone(), None);
        if !ok {
            let Some(ViewerEvent::Ended(r)) = wait(&vrx, 15, |e| matches!(e, ViewerEvent::Ended(_))) else { panic!() };
            assert!(r.contains("senha"), "{r}");
            assert!(wait(&hrx, 5, |e| matches!(e, HostEvent::AuthFailed { .. })).is_some());
            continue;
        }
        let Some(ViewerEvent::Connected { sas, monitors, .. }) = wait(&vrx, 15, |e| matches!(e, ViewerEvent::Connected { .. })) else { panic!("não conectou") };
        assert!(!monitors.is_empty());
        let Some(HostEvent::Started { sas: hsas, .. }) = wait(&hrx, 5, |e| matches!(e, HostEvent::Started { .. })) else { panic!() };
        assert_eq!(sas, hsas);
        // O anfitrião anuncia que sabe mandar som (lista de recursos depois do Welcome).
        assert!(wait(&vrx, 5, |e| matches!(e, ViewerEvent::Audio { available: true })).is_some(), "o som não foi anunciado");
        // Recebe a tela.
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let r = remote.lock().unwrap();
            if r.version > 0 && r.dec.w > 0 {
                break;
            }
            drop(r);
            assert!(Instant::now() < end, "nenhum quadro recebido");
            std::thread::sleep(Duration::from_millis(50));
        }
        // Mouse remoto e chat.
        vh.cmd.send(session::Cmd::Input(elo_proto::msg::Input::MouseMove { x: 37, y: 41 })).unwrap();
        vh.cmd.send(session::Cmd::Chat("olá".into())).unwrap();
        assert!(wait(&hrx, 5, |e| matches!(e, HostEvent::Chat(t) if t == "olá")).is_some());
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let c = remote.lock().unwrap().cursor;
            if c == Some((37, 41)) {
                break;
            }
            assert!(Instant::now() < end, "o cursor não chegou a 37,41: {c:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
        // Arquivo do visualizador para o anfitrião.
        let f = dir.join("teste.txt");
        std::fs::write(&f, vec![b'x'; 500_000]).unwrap();
        vh.cmd.send(session::Cmd::SendFile(f.clone())).unwrap();
        let Some(HostEvent::File(t)) = wait(&hrx, 10, |e| matches!(e, HostEvent::File(t) if t.finished)) else { panic!("arquivo não chegou") };
        assert_eq!(std::fs::metadata(t.path.unwrap()).unwrap().len(), 500_000);
        // Gerenciador de arquivos: lista a pasta, baixa um arquivo e envia para uma subpasta.
        let shared = dir.join("compartilhada");
        std::fs::create_dir_all(shared.join("sub")).unwrap();
        std::fs::write(shared.join("remoto.txt"), vec![b'r'; 1000]).unwrap();
        vh.cmd.send(session::Cmd::ListDir(shared.to_string_lossy().into_owned())).unwrap();
        let Some(ViewerEvent::Listing(l)) = wait(&vrx, 5, |e| matches!(e, ViewerEvent::Listing(_))) else { panic!("listagem não chegou") };
        assert!(l.error.is_none(), "{:?}", l.error);
        assert!(l.entries[0].dir && l.entries[0].name == "sub", "pastas primeiro: {:?}", l.entries);
        assert!(l.entries.iter().any(|e| e.name == "remoto.txt" && e.size == 1000));
        vh.cmd.send(session::Cmd::ListDir(shared.join("nao-existe").to_string_lossy().into_owned())).unwrap();
        let Some(ViewerEvent::Listing(l)) = wait(&vrx, 5, |e| matches!(e, ViewerEvent::Listing(_))) else { panic!() };
        assert!(l.error.is_some());
        // Unidades e discos: lista da raiz de cada um, sem pasta de cima.
        vh.cmd.send(session::Cmd::ListDir(elo_proto::msg::DRIVES.into())).unwrap();
        let Some(ViewerEvent::Listing(l)) = wait(&vrx, 5, |e| matches!(e, ViewerEvent::Listing(_))) else { panic!() };
        assert!(l.path == elo_proto::msg::DRIVES && l.parent.is_none() && l.error.is_none(), "{l:?}");
        assert!(!l.entries.is_empty() && l.entries.iter().all(|e| e.dir && std::path::Path::new(&e.name).is_absolute()), "{:?}", l.entries);
        vh.cmd.send(session::Cmd::Download(shared.join("remoto.txt").to_string_lossy().into_owned())).unwrap();
        let Some(ViewerEvent::File(t)) = wait(&vrx, 10, |e| matches!(e, ViewerEvent::File(t) if t.incoming && t.finished)) else { panic!("download não chegou") };
        assert_eq!(std::fs::read(t.path.unwrap()).unwrap(), vec![b'r'; 1000]);
        vh.cmd.send(session::Cmd::Upload(f.clone(), shared.join("sub").to_string_lossy().into_owned())).unwrap();
        let Some(HostEvent::File(t)) = wait(&hrx, 10, |e| matches!(e, HostEvent::File(t) if t.incoming && t.finished)) else { panic!("upload não chegou") };
        let up = t.path.unwrap();
        assert!(up.starts_with(shared.join("sub")), "{}", up.display());
        assert_eq!(std::fs::metadata(&up).unwrap().len(), 500_000);
        // Retirar "Arquivos" para o que já está em andamento, dos dois lados, e sem deixar parcial.
        let grande = dir.join("grande.bin");
        std::fs::write(&grande, vec![7u8; 64 * 1024 * 1024]).unwrap();
        let destino = shared.join("revogado");
        std::fs::create_dir_all(&destino).unwrap();
        vh.cmd.send(session::Cmd::Upload(grande, destino.to_string_lossy().into_owned())).unwrap();
        assert!(wait(&hrx, 10, |e| matches!(e, HostEvent::File(t) if t.incoming && t.done > 0)).is_some(), "o envio não começou");
        hh.cmd.send(session::Cmd::Permissions(elo_proto::msg::Permissions { files: false, ..Default::default() })).unwrap();
        assert!(wait(&hrx, 10, |e| matches!(e, HostEvent::File(t) if t.incoming && t.error.is_some())).is_some(), "o recebimento continuou depois de retirar a permissão");
        assert!(wait(&vrx, 10, |e| matches!(e, ViewerEvent::File(t) if !t.incoming && t.error.is_some())).is_some(), "quem enviava não soube");
        assert_eq!(std::fs::read_dir(&destino).unwrap().count(), 0, "ficou arquivo pela metade");
        hh.cmd.send(session::Cmd::Permissions(Default::default())).unwrap();
        // Terminal: só com permissão de controle, e quem está lá fica sabendo.
        hh.cmd.send(session::Cmd::Permissions(elo_proto::msg::Permissions { control: false, ..Default::default() })).unwrap();
        assert!(wait(&vrx, 10, |e| matches!(e, ViewerEvent::Permissions(p) if !p.control)).is_some());
        let antes = TERMINAIS.load(std::sync::atomic::Ordering::SeqCst);
        vh.cmd.send(session::Cmd::OpenTerminal).unwrap();
        assert!(wait(&vrx, 10, |e| matches!(e, ViewerEvent::Notice(t) if t.contains("terminal"))).is_some(), "sem controle, o terminal não foi recusado");
        assert_eq!(TERMINAIS.load(std::sync::atomic::Ordering::SeqCst), antes);
        hh.cmd.send(session::Cmd::Permissions(Default::default())).unwrap();
        assert!(wait(&vrx, 10, |e| matches!(e, ViewerEvent::Permissions(p) if p.control)).is_some());
        vh.cmd.send(session::Cmd::OpenTerminal).unwrap();
        assert!(wait(&hrx, 10, |e| matches!(e, HostEvent::Chat(t) if t.contains("abriu o terminal"))).is_some(), "quem está lá não soube do terminal");
        assert_eq!(TERMINAIS.load(std::sync::atomic::Ordering::SeqCst), antes + 1);
        // Reiniciar: o anfitrião responde com o motivo combinado (o visualizador reconecta).
        let antes = REINICIOS.load(std::sync::atomic::Ordering::SeqCst);
        vh.cmd.send(session::Cmd::Restart).unwrap();
        let Some(ViewerEvent::Ended(r)) = wait(&vrx, 10, |e| matches!(e, ViewerEvent::Ended(_))) else { panic!("a sessão não terminou ao reiniciar") };
        assert_eq!(r, elo_proto::msg::BYE_RESTART);
        assert!(wait(&hrx, 10, |e| matches!(e, HostEvent::Ended(_))).is_some());
        assert_eq!(REINICIOS.load(std::sync::atomic::Ordering::SeqCst), antes + 1);
        let _ = hh;
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn tls_with_pinned_certificate() {
    use std::io::{BufRead, BufReader};
    let port = 23000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-tls-{port}"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--self-signed"]).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut fp = String::new();
    for _ in 0..5 {
        let mut l = String::new();
        err.read_line(&mut l).unwrap();
        if let Some(x) = l.split("apps: ").nth(1) {
            fp = x.trim().to_string();
            break;
        }
    }
    let _srv = Server(child);
    assert_eq!(fp.len(), 64, "impressão digital não encontrada");
    std::thread::sleep(Duration::from_millis(300));
    let good = client::start(ServerCfg { address: format!("127.0.0.1:{port}"), tls: true, pin: fp.clone() }, [3u8; 32], "A".into());
    assert!(wait(&good.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    let bad = client::start(ServerCfg { address: format!("127.0.0.1:{port}"), tls: true, pin: "00".repeat(32) }, [4u8; 32], "B".into());
    let Some(Event::Offline { reason }) = wait(&bad.rx, 10, |e| matches!(e, Event::Offline { .. })) else { panic!() };
    assert!(reason.contains("TLS") || reason.contains("certificado"), "{reason}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Servidor embutido (como o app usa): sobe numa thread, o cliente conecta
/// fixando a impressão digital, e ao parar a porta fica livre para religar.
#[test]
fn background_server_restarts_on_same_port() {
    let dir = std::env::temp_dir().join(format!("elo-bg-{}", std::process::id()));
    let cfg = |listen: String| elo_server::Config { listen, data: dir.clone(), tls: elo_server::Tls::SelfSigned, retention_days: 90, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::Off };
    let bg = elo_server::Background::start(cfg("127.0.0.1:0".into())).unwrap();
    assert!(bg.running());
    let port = bg.local_addr.port();
    let fp = bg.fingerprint.clone().unwrap();
    assert_eq!(elo_server::self_signed_fingerprint(&dir).as_deref(), Some(fp.as_str()));
    let addr = format!("127.0.0.1:{port}");
    let c = client::start(ServerCfg { address: addr.clone(), tls: true, pin: fp.clone() }, [5u8; 32], "Local".into());
    let Some(Event::Online { id }) = wait(&c.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("não conectou ao servidor embutido") };
    // Porta ocupada: erro claro na hora de iniciar.
    assert!(elo_server::Background::start(cfg(addr.clone())).is_err());
    drop(bg);
    assert!(wait(&c.rx, 10, |e| matches!(e, Event::Offline { .. })).is_some(), "a conexão deveria cair ao parar o servidor");
    // Religa na mesma porta; mesmo certificado e mesmo ID.
    let bg = elo_server::Background::start(cfg(addr)).unwrap();
    assert_eq!(bg.fingerprint.as_deref(), Some(fp.as_str()));
    let Some(Event::Online { id: again }) = wait(&c.rx, 40, |e| matches!(e, Event::Online { .. })) else { panic!("não reconectou") };
    assert_eq!(again, id);
    c.tx.send(client::Command::Quit).unwrap();
    drop(bg);
    let _ = std::fs::remove_dir_all(dir);
}

/// Como fica atrás do Cloudflare Tunnel: o cloudflared (local) fala WebSocket
/// sem TLS com o servidor; um lado usa WebSocket e o outro o protocolo direto.
#[test]
fn websocket_like_cloudflare_tunnel() {
    let dir = std::env::temp_dir().join(format!("elo-ws-{}", std::process::id()));
    let bg = elo_server::Background::start(elo_server::Config { listen: "127.0.0.1:0".into(), data: dir.clone(), tls: elo_server::Tls::SelfSigned, retention_days: 90, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::Off }).unwrap();
    let port = bg.local_addr.port();
    let fp = bg.fingerprint.clone().unwrap();
    let direct = ServerCfg { address: format!("127.0.0.1:{port}"), tls: true, pin: fp.clone() };
    let ws = ServerCfg { address: format!("ws://127.0.0.1:{port}/"), tls: false, pin: String::new() };
    // wss direto no servidor (certificado fixado) também funciona.
    let wss = client::start(ServerCfg { address: format!("wss://127.0.0.1:{port}"), tls: true, pin: fp }, [8u8; 32], "C".into());
    assert!(wait(&wss.rx, 10, |e| matches!(e, Event::Online { .. })).is_some(), "wss não conectou");
    wss.tx.send(client::Command::Quit).unwrap();

    let host = client::start(direct.clone(), [6u8; 32], "Anfitrião".into());
    let viewer = client::start(ws.clone(), [7u8; 32], "Visualizador".into());
    let Some(Event::Online { id: host_id }) = wait(&host.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("anfitrião offline") };
    let Some(Event::Online { id: viewer_id }) = wait(&viewer.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("visualizador (WebSocket) offline") };
    // O botão "Testar" das configurações: pelo WebSocket, o mesmo servidor devolve o mesmo ID.
    assert_eq!(client::probe(&ws, &[7u8; 32], "Visualizador").unwrap(), viewer_id);
    assert!(client::probe(&ServerCfg { address: "ws://127.0.0.1:9".into(), tls: false, pin: String::new() }, &[7u8; 32], "x").is_err());
    if !test_screen() {
        return;
    }
    viewer.tx.send(client::Command::Connect { target: host_id.clone() }).unwrap();
    let Some(Event::SessionReady { session: vs, secret: vsec, .. }) = wait(&viewer.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
    let Some(Event::Incoming { session: hs, secret: hsec, from_id, .. }) = wait(&host.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
    assert_eq!((hs, &from_id), (vs, &viewer_id));
    let (htx, hrx) = channel();
    let opt = HostOptions { passwords: vec![elo_proto::secure::HostSecret::hashed("s3nha-ws")], name: "Anfitrião".into(), downloads: dir.join("recebidos"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: true, id: host_id.clone(), tech_ca: None, support_code: String::new(), support_tech: String::new(), techs_direct: false, file_roots: Vec::new() };
    let _hh = session::host(direct, hs, hsec, from_id, "Visualizador".into(), opt, htx);
    let remote = Arc::new(Mutex::new(Remote::default()));
    let (vtx, vrx) = channel();
    let vh = session::viewer(ws, vs, vsec, "s3nha-ws".into(), viewer_id.clone(), "Visualizador".into(), dir.join("baixados"), remote.clone(), vtx, host_id.clone(), None);
    assert!(wait(&vrx, 15, |e| matches!(e, ViewerEvent::Connected { .. })).is_some(), "sessão por WebSocket não conectou");
    let end = Instant::now() + Duration::from_secs(15);
    while remote.lock().unwrap().version == 0 {
        assert!(Instant::now() < end, "nenhum quadro recebido pelo WebSocket");
        std::thread::sleep(Duration::from_millis(50));
    }
    vh.cmd.send(session::Cmd::Chat("via túnel".into())).unwrap();
    assert!(wait(&hrx, 5, |e| matches!(e, HostEvent::Chat(t) if t == "via túnel")).is_some());
    let f = dir.join("ws.bin");
    std::fs::write(&f, (0..500_000u32).map(|i| (i % 251) as u8).collect::<Vec<_>>()).unwrap();
    vh.cmd.send(session::Cmd::SendFile(f.clone())).unwrap();
    let Some(HostEvent::File(t)) = wait(&hrx, 10, |e| matches!(e, HostEvent::File(t) if t.finished)) else { panic!("arquivo não chegou") };
    assert_eq!(std::fs::read(t.path.unwrap()).unwrap(), std::fs::read(&f).unwrap());
    // Painel do servidor: os dois online e a sessão em andamento.
    let st = bg.stats();
    assert!(st.online.iter().any(|d| d.id == host_id && d.name == "Anfitrião"));
    assert!(st.online.iter().any(|d| d.id == viewer_id));
    assert!(st.active.iter().any(|x| x.host_id == host_id && x.viewer_name == "Visualizador"));
    vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(wait(&hrx, 10, |e| matches!(e, HostEvent::Ended(_))).is_some());
    // Ao terminar, vai para o histórico (com nomes e volume).
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let st = bg.stats();
        if let Some(x) = st.recent.iter().find(|x| x.host_id == host_id) {
            assert_eq!(x.host_name, "Anfitrião");
            assert!(x.bytes > 500_000 && x.end >= x.start);
            assert!(st.active.is_empty());
            break;
        }
        assert!(Instant::now() < end, "a sessão não entrou no histórico");
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(bg);
    let _ = std::fs::remove_dir_all(dir);
}

/// Retenção do histórico (LGPD): sessões mais antigas que o prazo são apagadas.
#[test]
fn session_log_retention() {
    let dir = std::env::temp_dir().join(format!("elo-retencao-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let velha = agora - 100 * 86_400;
    let nova = agora - 86_400;
    std::fs::write(dir.join("sessoes.jsonl"), format!("{{\"anfitriao\":\"111111111\",\"visualizador\":\"222222222\",\"inicio\":{velha},\"fim\":{velha},\"bytes\":1}}\n{{\"anfitriao\":\"333333333\",\"visualizador\":\"444444444\",\"inicio\":{nova},\"fim\":{nova},\"bytes\":2}}\n")).unwrap();
    // Na subida, com 90 dias: some só a de 100 dias atrás.
    let bg = elo_server::Background::start(elo_server::Config { listen: "127.0.0.1:0".into(), data: dir.clone(), tls: elo_server::Tls::SelfSigned, retention_days: 90, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::Off }).unwrap();
    let ids: Vec<String> = bg.stats().recent.iter().map(|x| x.host_id.clone()).collect();
    assert_eq!(ids, vec!["333333333".to_string()]);
    // Prazo menor que a idade da que sobrou: o histórico fica vazio.
    bg.set_retention_days(0);
    assert_eq!(bg.stats().recent.len(), 1, "0 = guardar para sempre");
    std::fs::write(dir.join("sessoes.jsonl"), format!("{{\"anfitriao\":\"333333333\",\"visualizador\":\"444444444\",\"inicio\":{nova},\"fim\":{velha},\"bytes\":2}}\n")).unwrap();
    bg.set_retention_days(30);
    assert!(bg.stats().recent.is_empty());
    drop(bg);
    let _ = std::fs::remove_dir_all(dir);
}

/// Wake-on-LAN: o servidor guarda o MAC de quem se apresentou e, quando
/// alguém pede para ligar esse computador, repassa aos Elos da rede dele.
#[test]
fn wake_on_lan_relay() {
    use elo_proto::ctrl::{FromServer, ToServer};
    use elo_proto::frame::{read_frame, write_frame};
    let dir = std::env::temp_dir().join(format!("elo-wol-{}", std::process::id()));
    let bg = elo_server::Background::start(elo_server::Config { listen: "127.0.0.1:0".into(), data: dir.clone(), tls: elo_server::Tls::SelfSigned, retention_days: 90, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::Off }).unwrap();
    let cfg = ServerCfg { address: format!("127.0.0.1:{}", bg.local_addr.port()), tls: true, pin: bg.fingerprint.clone().unwrap() };
    // O computador que vai ser desligado se apresenta com o MAC dele e sai.
    let mut c = elo_core::net::connect(&cfg).unwrap();
    let hello = ToServer::Hello { token: [12u8; 32], name: "Desligado".into(), os: "Linux".into(), version: elo_proto::PROTOCOL_VERSION, mac: "aa:bb:cc:dd:ee:ff".into() };
    write_frame(&mut c, &postcard::to_stdvec(&hello).unwrap()).unwrap();
    let FromServer::Welcome { id: off } = postcard::from_bytes(&read_frame(&mut c).unwrap()).unwrap() else { panic!() };
    drop(c);
    let saved = read_file(&dir.join("dispositivos.json"));
    assert!(saved.contains("aa:bb:cc:dd:ee:ff"), "{saved}");
    // Quem pede está na mesma rede (127.0.0.1): conta como repassador.
    let b = client::start(cfg.clone(), [13u8; 32], "Pede".into());
    let Some(Event::Online { id: b_id }) = wait(&b.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("offline") };
    std::thread::sleep(Duration::from_millis(300));
    b.tx.send(client::Command::Wake { target: off.clone() }).unwrap();
    let Some(Event::WakeSent { target, relays }) = wait(&b.rx, 10, |e| matches!(e, Event::WakeSent { .. } | Event::Error(_))) else { panic!("sem resposta ao pedido de ligar") };
    assert_eq!(target, off);
    assert!(relays >= 1, "nenhum Elo da rede repassou");
    // Computador já ligado: erro claro.
    b.tx.send(client::Command::Wake { target: b_id }).unwrap();
    let Some(Event::Error(m)) = wait(&b.rx, 10, |e| matches!(e, Event::Error(_))) else { panic!() };
    assert!(m.contains("já está ligado"), "{m}");
    drop(bg);
    let _ = std::fs::remove_dir_all(dir);
}

/// Quem pediu acesso (sem senha) e desistiu: o pedido some do anfitrião, em
/// vez de ficar esperando resposta na tela.
#[test]
fn cancelled_request_disappears() {
    let port = 24000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-pedido-{port}"));
    let _srv = Server(Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(500));
    let cfg = ServerCfg { address: format!("127.0.0.1:{port}"), tls: false, pin: String::new() };
    let host = client::start(cfg.clone(), [5u8; 32], "Anfitrião".into());
    let viewer = client::start(cfg.clone(), [6u8; 32], "Visualizador".into());
    let Some(Event::Online { id: host_id }) = wait(&host.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("anfitrião offline") };
    let Some(Event::Online { id: viewer_id }) = wait(&viewer.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("visualizador offline") };
    viewer.tx.send(client::Command::Connect { target: host_id.clone() }).unwrap();
    let Some(Event::SessionReady { session: vs, secret: vsec, .. }) = wait(&viewer.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
    let Some(Event::Incoming { session: hs, secret: hsec, from_id, .. }) = wait(&host.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
    let (htx, hrx) = channel();
    let opt = HostOptions { passwords: vec!["s3nha-temp".into()], name: "Anfitrião".into(), downloads: dir.join("recebidos"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: true, id: host_id.clone(), tech_ca: None, support_code: String::new(), support_tech: String::new(), techs_direct: false, file_roots: Vec::new() };
    let _hh = session::host(cfg.clone(), hs, hsec, from_id, "Visualizador".into(), opt, htx);
    let (vtx, vrx) = channel();
    let vh = session::viewer(cfg.clone(), vs, vsec, String::new(), viewer_id, "Visualizador".into(), dir.join("baixados"), Arc::new(Mutex::new(Remote::default())), vtx, host_id.clone(), None);
    // Sem senha: vira pedido na tela do anfitrião.
    // (Guarda o pedido, como a tela do app: ninguém respondeu ainda.)
    let Some(HostEvent::Ask { reply: _pending, .. }) = wait(&hrx, 10, |e| matches!(e, HostEvent::Ask { .. })) else { panic!("o pedido não chegou ao anfitrião") };
    assert!(wait(&vrx, 5, |e| matches!(e, ViewerEvent::Waiting { sas } if !sas.is_empty())).is_some(), "o código de verificação tem de aparecer antes do aceite");
    // Quem pediu cancela.
    vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let ended = wait(&hrx, 8, |e| matches!(e, HostEvent::Ended(_)));
    let Some(HostEvent::Ended(r)) = ended else { panic!("o anfitrião continuou esperando a resposta") };
    assert_eq!(r, session::GAVE_UP);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Empresas: primeiro administrador, empresa, Elo Cliente pelo convite,
/// regras de quem conecta em quem, pedido de ajuda e entrada do técnico.
#[test]
fn companies_techs_and_help_requests() {
    use elo_proto::ctrl::Manage;
    let port = 25000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-empresas-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _srv = Server(Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(500));
    let cfg = ServerCfg { address: format!("127.0.0.1:{port}"), tls: false, pin: String::new() };
    let setup = read_file(&dir.join("primeiro-acesso.txt"));
    let code = setup.split_whitespace().find(|w| w.len() == 9 && w.contains('-')).expect("código no arquivo").to_string();

    // Técnico: sem técnicos ainda, o servidor pede o primeiro acesso.
    let tech = client::start(cfg.clone(), [11u8; 32], "Notebook do técnico".into());
    let Some(Event::Online { id: tech_id }) = wait(&tech.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("técnico offline") };
    let Some(Event::Features(f)) = wait(&tech.rx, 5, |e| matches!(e, Event::Features(_))) else { panic!("sem recursos") };
    assert!(f.contains(&"empresas".to_string()));
    // AGPL, seção 13: o servidor informa a versão e o código-fonte dele.
    assert!(f.iter().any(|x| x.starts_with("versao=elo-server ")), "{f:?}");
    assert!(f.iter().any(|x| x.strip_prefix("fonte=").is_some_and(|u| u.starts_with(elo_proto::build::REPO))), "{f:?}");
    let login = |password: &str, setup: Option<String>| client::Command::Login { user: "Ana".into(), password: password.into(), setup, name: "Ana Souza".into() };
    tech.tx.send(login("s3nha-da-ana", None)).unwrap();
    assert!(wait(&tech.rx, 5, |e| matches!(e, Event::NeedsSetup)).is_some(), "devia pedir o primeiro acesso");
    tech.tx.send(login("s3nha-da-ana", Some(code.clone()))).unwrap();
    let Some(Event::LoggedIn { user, admin, token, .. }) = wait(&tech.rx, 10, |e| matches!(e, Event::LoggedIn { .. })) else { panic!("não entrou") };
    assert_eq!(user, "ana");
    assert!(admin);
    assert!(!dir.join("primeiro-acesso.txt").exists(), "o código de primeiro acesso devia sumir");
    let gestao = read_file(&dir.join("gestao.json"));
    assert!(!gestao.contains("s3nha-da-ana") && gestao.contains("$argon2"), "a senha não pode ficar em texto");

    // Empresa nova.
    tech.tx.send(client::Command::Manage(Manage::CreateCompany { name: "Padaria Pão Quente".into() })).unwrap();
    let Some(Event::Overview(o)) = wait(&tech.rx, 5, |e| matches!(e, Event::Overview(o) if !o.companies.is_empty())) else { panic!("empresa não apareceu") };
    let company = o.companies[0].clone();

    // Elo Cliente com o convite.
    let ident = client::Identity { access: String::new(), company: Some((company.id.clone(), company.key.clone())), tech_token: None, tech_key: String::new() };
    let cli = client::start_with(cfg.clone(), [12u8; 32], "Caixa da padaria".into(), ident);
    let Some(Event::Online { id: cli_id }) = wait(&cli.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("cliente offline") };
    assert!(matches!(wait(&cli.rx, 5, |e| matches!(e, Event::Company { .. })), Some(Event::Company { name, .. }) if name == "Padaria Pão Quente"));
    let Some(Event::Overview(o)) = wait(&tech.rx, 5, |e| matches!(e, Event::Overview(o) if o.devices.iter().any(|d| d.company.is_some()))) else { panic!("cliente não apareceu no painel") };
    let d = o.devices.iter().find(|d| d.id == cli_id).unwrap();
    assert!(d.online && d.company.as_deref() == Some(company.id.as_str()));

    // Convite errado é recusado.
    let bad = client::start_with(cfg.clone(), [13u8; 32], "Intruso".into(), client::Identity { access: String::new(), company: Some((company.id.clone(), "chave-errada".into())), tech_token: None, tech_key: String::new() });
    assert!(matches!(wait(&bad.rx, 10, |e| matches!(e, Event::Error(_))), Some(Event::Error(m)) if m.contains("convite")));

    // Regras: computador comum não conecta no cliente; o cliente não conecta em ninguém.
    bad.tx.send(client::Command::Connect { target: cli_id.clone() }).unwrap();
    assert!(matches!(wait(&bad.rx, 5, |e| matches!(e, Event::Error(_))), Some(Event::Error(m)) if m.contains("técnicos")));
    cli.tx.send(client::Command::Connect { target: tech_id.clone() }).unwrap();
    assert!(matches!(wait(&cli.rx, 5, |e| matches!(e, Event::Error(_))), Some(Event::Error(m)) if m.contains("só recebe")));

    // Pedido de ajuda → painel; técnico assume → cliente sabe quem vai atender.
    cli.tx.send(client::Command::RequestHelp("a impressora parou".into())).unwrap();
    assert!(wait(&cli.rx, 5, |e| matches!(e, Event::HelpStatus { taken_by: None })).is_some());
    assert!(wait(&tech.rx, 5, |e| matches!(e, Event::Overview(o) if o.requests.iter().any(|r| r.message == "a impressora parou"))).is_some());
    tech.tx.send(client::Command::Manage(Manage::TakeRequest { device: cli_id.clone() })).unwrap();
    assert!(matches!(wait(&cli.rx, 5, |e| matches!(e, Event::HelpStatus { taken_by: Some(_) })), Some(Event::HelpStatus { taken_by: Some(n) }) if n == "Ana Souza"));

    // Técnico conecta: o convite chega ao cliente com o nome do técnico.
    tech.tx.send(client::Command::Connect { target: cli_id.clone() }).unwrap();
    assert!(wait(&tech.rx, 5, |e| matches!(e, Event::SessionReady { .. })).is_some());
    assert!(matches!(wait(&cli.rx, 5, |e| matches!(e, Event::Incoming { .. })), Some(Event::Incoming { from_name, .. }) if from_name == "Ana Souza (técnico)"));

    // Senha errada; e retomar com o token noutro app.
    let other = client::start(cfg.clone(), [14u8; 32], "Outro".into());
    assert!(wait(&other.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    other.tx.send(client::Command::Login { user: "ana".into(), password: "errada-errada".into(), setup: None, name: String::new() }).unwrap();
    assert!(wait(&other.rx, 10, |e| matches!(e, Event::AuthError(_))).is_some());
    other.tx.send(client::Command::SetIdentity(client::Identity { access: String::new(), company: None, tech_token: Some(token.clone()), tech_key: String::new() })).unwrap();
    other.tx.send(client::Command::Quit).unwrap();
    let again = client::start_with(cfg.clone(), [14u8; 32], "Outro".into(), client::Identity { access: String::new(), company: None, tech_token: Some(token), tech_key: String::new() });
    assert!(matches!(wait(&again.rx, 10, |e| matches!(e, Event::LoggedIn { .. })), Some(Event::LoggedIn { user, .. }) if user == "ana"));

    // Quem não é técnico não consegue aparecer como "(técnico)".
    let fake = client::start(cfg.clone(), [15u8; 32], "Falso".into());
    assert!(wait(&fake.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    fake.tx.send(client::Command::Connect { target: tech_id.clone() }).unwrap();
    let Some(Event::Incoming { from_name, .. }) = wait(&tech.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
    assert!(!from_name.contains('('), "{from_name}");

    // Técnico removido perde o acesso na conexão que já estava aberta.
    tech.tx.send(client::Command::Manage(Manage::CreateTech { user: "beto".into(), name: "Beto".into(), password: "s3nha-do-beto".into(), admin: false })).unwrap();
    assert!(wait(&tech.rx, 5, |e| matches!(e, Event::Overview(o) if o.techs.iter().any(|t| t.user == "beto"))).is_some());
    let beto = client::start(cfg.clone(), [16u8; 32], "Notebook do Beto".into());
    assert!(wait(&beto.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    beto.tx.send(client::Command::Login { user: "beto".into(), password: "s3nha-do-beto".into(), setup: None, name: String::new() }).unwrap();
    assert!(wait(&beto.rx, 10, |e| matches!(e, Event::LoggedIn { .. })).is_some());
    // Beto não é administrador: não troca a senha de ninguém, nem a própria sem a atual.
    beto.tx.send(client::Command::Manage(Manage::SetPassword { user: "beto".into(), password: "outra-senha".into() })).unwrap();
    assert!(wait(&beto.rx, 5, |e| matches!(e, Event::Error(m) if m.contains("administrador"))).is_some());
    tech.tx.send(client::Command::Manage(Manage::DeleteTech { user: "beto".into() })).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    beto.tx.send(client::Command::Connect { target: cli_id.clone() }).unwrap();
    let refused = wait(&beto.rx, 5, |e| matches!(e, Event::SessionReady { .. } | Event::Error(_) | Event::AuthError(_)));
    assert!(!matches!(refused, Some(Event::SessionReady { .. }) | None), "técnico removido ainda conectou");

    // O histórico guarda qual técnico fez o acesso (quando a sessão abre e fecha).
    for c in [&tech, &cli, &bad, &again, &fake, &beto] {
        let _ = c.tx.send(client::Command::Quit);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Organização: servidor fechado por código de acesso, pedido de entrada,
/// aprovação e recusa pelo administrador, e o registro de tudo isso.
#[test]
fn organization_access_and_membership() {
    use elo_proto::cert;
    use elo_proto::ctrl::{Manage, Registration};
    let port = 32000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-organizacao-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _srv = Server(Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(500));
    let cfg = ServerCfg { address: format!("127.0.0.1:{port}"), tls: false, pin: String::new() };
    let setup = read_file(&dir.join("primeiro-acesso.txt"));
    let code = setup.split_whitespace().find(|w| w.len() == 9 && w.contains('-')).expect("código no arquivo").to_string();

    // Administrador e um computador que já usava o servidor antes de fechar.
    let admin = client::start(cfg.clone(), [61u8; 32], "Notebook da Ana".into());
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    admin.tx.send(client::Command::Login { user: "ana".into(), password: "s3nha-da-ana".into(), setup: Some(code), name: "Ana".into() }).unwrap();
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::LoggedIn { .. })).is_some());
    let old = client::start(cfg.clone(), [62u8; 32], "Recepção".into());
    assert!(wait(&old.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    admin.tx.send(client::Command::Manage(Manage::CreateCompany { name: "Padaria".into() })).unwrap();
    let Some(Event::Overview(o)) = wait(&admin.rx, 5, |e| matches!(e, Event::Overview(o) if !o.companies.is_empty())) else { panic!("empresa não apareceu") };
    let company = o.companies[0].clone();

    // Fecha o servidor: o código de acesso aparece para o administrador.
    admin.tx.send(client::Command::Manage(Manage::SetOrg { name: "Suporte GuruFood".into(), private: true })).unwrap();
    let Some(Event::Org(info)) = wait(&admin.rx, 5, |e| matches!(e, Event::Org(i) if i.private)) else { panic!("sem dados da organização") };
    assert_eq!(info.name, "Suporte GuruFood");
    assert_eq!(info.code.len(), 19, "{}", info.code);
    let access = info.code.clone();

    // Quem já usava continua, mesmo reconectando.
    old.tx.send(client::Command::Quit).unwrap();
    let old = client::start(cfg.clone(), [62u8; 32], "Recepção".into());
    assert!(wait(&old.rx, 10, |e| matches!(e, Event::Online { .. })).is_some(), "computador antigo perdeu o acesso");

    // Computador novo sem código: não ganha ID e para de tentar.
    let new = client::start(cfg.clone(), [63u8; 32], "Notebook da Bia".into());
    let got = wait(&new.rx, 10, |e| matches!(e, Event::Online { .. } | Event::AccessRequired { .. }));
    assert!(matches!(&got, Some(Event::AccessRequired { org, wrong: false }) if org == "Suporte GuruFood"), "{got:?}");
    // Código errado.
    new.tx.send(client::Command::SetIdentity(client::Identity { access: "abcd-efgh-jkmn-pqrs".into(), ..Default::default() })).unwrap();
    let got = wait(&new.rx, 10, |e| matches!(e, Event::Online { .. } | Event::AccessRequired { .. }));
    assert!(matches!(got, Some(Event::AccessRequired { wrong: true, .. })), "{got:?}");
    // Código certo (digitado de outro jeito): entra e vê a organização.
    let bia_key = cert::new_secret();
    let bia_pub = cert::to_hex(&cert::public_of(&bia_key));
    new.tx.send(client::Command::SetIdentity(client::Identity { access: access.to_uppercase().replace('-', " "), tech_key: bia_pub.clone(), ..Default::default() })).unwrap();
    assert!(wait(&new.rx, 10, |e| matches!(e, Event::Online { .. })).is_some(), "o código certo não entrou");
    let Some(Event::Features(f)) = wait(&new.rx, 5, |e| matches!(e, Event::Features(_))) else { panic!("sem recursos") };
    assert!(f.contains(&"org=Suporte GuruFood".to_string()) && f.contains(&"privado".to_string()), "{f:?}");

    // Pedido de entrada: fica esperando; o administrador vê os dados.
    let reg = |name: &str, email: &str, key: &str| client::Command::Register(Registration { name: name.into(), email: email.into(), phone: "11 99999-0000".into(), password: "s3nha-boa".into(), key: key.into() });
    new.tx.send(reg("Bia Lima", "Bia@Exemplo.com", &bia_pub)).unwrap();
    let Some(Event::Pending { user, token, .. }) = wait(&new.rx, 10, |e| matches!(e, Event::Pending { .. })) else { panic!("pedido não foi aceito") };
    assert_eq!(user, "bia@exemplo.com");
    assert!(wait(&admin.rx, 5, |e| matches!(e, Event::Org(i) if i.requests.iter().any(|r| r.user == user && r.name == "Bia Lima" && r.key == bia_pub))).is_some());
    // Pedido repetido com o mesmo e-mail é recusado.
    new.tx.send(reg("Outra Pessoa", "bia@exemplo.com", "")).unwrap();
    assert!(wait(&new.rx, 5, |e| matches!(e, Event::Error(m) if m.contains("esperando aprovação"))).is_some());
    // Aprovado: entra sozinho, com a chave do app anotada para a aprovação.
    admin.tx.send(client::Command::Manage(Manage::Approve { user: user.clone(), admin: false })).unwrap();
    assert!(matches!(wait(&new.rx, 10, |e| matches!(e, Event::LoggedIn { .. })), Some(Event::LoggedIn { user: u, token: t, admin: false, .. }) if u == user && t == token));
    let Some(Event::Overview(o)) = wait(&admin.rx, 5, |e| matches!(e, Event::Overview(o) if o.techs.iter().any(|t| t.user == "bia@exemplo.com"))) else { panic!("Bia não virou técnica") };
    assert!(o.techs.iter().find(|t| t.user == user).unwrap().keys.iter().any(|k| k.key == bia_pub));

    // Recusa: quem pediu fica sabendo.
    let caio = client::start_with(cfg.clone(), [64u8; 32], "Notebook do Caio".into(), client::Identity { access: access.clone(), ..Default::default() });
    assert!(wait(&caio.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    caio.tx.send(reg("Caio Dias", "caio@exemplo.com", "")).unwrap();
    assert!(wait(&caio.rx, 10, |e| matches!(e, Event::Pending { .. })).is_some());
    admin.tx.send(client::Command::Manage(Manage::Reject { user: "caio@exemplo.com".into() })).unwrap();
    assert!(wait(&caio.rx, 10, |e| matches!(e, Event::AuthError(m) if m.contains("recusado"))).is_some());

    // Código trocado: o antigo não vale para computadores novos; quem entrou continua.
    admin.tx.send(client::Command::Manage(Manage::NewOrgCode)).unwrap();
    assert!(wait(&admin.rx, 5, |e| matches!(e, Event::Org(i) if i.code != access)).is_some());
    let late = client::start_with(cfg.clone(), [65u8; 32], "Atrasado".into(), client::Identity { access: access.clone(), ..Default::default() });
    assert!(matches!(wait(&late.rx, 10, |e| matches!(e, Event::Online { .. } | Event::AccessRequired { .. })), Some(Event::AccessRequired { wrong: true, .. })));
    caio.tx.send(client::Command::Quit).unwrap();
    let caio = client::start(cfg.clone(), [64u8; 32], "Notebook do Caio".into());
    assert!(wait(&caio.rx, 10, |e| matches!(e, Event::Online { .. })).is_some(), "quem já entrou perdeu o acesso com o código novo");

    // Elo Cliente entra pelo convite da empresa, sem o código.
    let cli = client::start_with(cfg.clone(), [66u8; 32], "Caixa".into(), client::Identity { company: Some((company.id.clone(), company.key.clone())), ..Default::default() });
    assert!(wait(&cli.rx, 10, |e| matches!(e, Event::Online { .. })).is_some(), "o convite não abriu o servidor fechado");

    // O registro conta quem pediu, quem aprovou e quem foi barrado.
    std::thread::sleep(Duration::from_millis(300));
    let log = read_file(&dir.join("organizacao.jsonl"));
    for ev in ["servidor_fechado", "acesso_negado", "entrou_no_servidor", "pedido", "aprovado", "recusado", "codigo_trocado", "login"] {
        assert!(log.contains(&format!("\"evento\":\"{ev}\"")), "falta {ev} no registro:\n{log}");
    }
    assert!(log.contains("11 99999-0000") && log.contains("Bia Lima"));
    for c in [&admin, &old, &new, &caio, &late, &cli] {
        let _ = c.tx.send(client::Command::Quit);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Provedor OpenID Connect de mentira (HTTP local): descoberta e chaves.
fn fake_idp() -> (String, ring::signature::EcdsaKeyPair) {
    use base64::Engine;
    use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let pt = kp.public_key().as_ref().to_vec();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let issuer = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let iss = issuer.clone();
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        for s in l.incoming().flatten() {
            let mut r = std::io::BufReader::new(s);
            let mut line = String::new();
            let _ = r.read_line(&mut line);
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) <= 2 {
                    break;
                }
            }
            let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
            let body = if path.ends_with("/.well-known/openid-configuration") {
                serde_json::json!({"issuer": iss, "authorization_endpoint": format!("{iss}/auth"), "token_endpoint": format!("{iss}/token"), "jwks_uri": format!("{iss}/jwks")}).to_string()
            } else if path.ends_with("/jwks") {
                serde_json::json!({"keys": [{"kty": "EC", "kid": "k1", "crv": "P-256", "x": b64.encode(&pt[1..33]), "y": b64.encode(&pt[33..65])}]}).to_string()
            } else {
                String::new()
            };
            let mut s = r.into_inner();
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (issuer, kp)
}

fn id_token(kp: &ring::signature::EcdsaKeyPair, issuer: &str, sub: &str, email: &str, nonce: &str) -> String {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let h = b64.encode(serde_json::json!({"alg": "ES256", "kid": "k1"}).to_string());
    let c = b64.encode(serde_json::json!({"iss": issuer, "sub": sub, "aud": "elo-app", "exp": now + 300, "iat": now, "nonce": nonce, "email": email, "email_verified": true, "name": "Duda Reis"}).to_string());
    let msg = format!("{h}.{c}");
    let sig = kp.sign(&ring::rand::SystemRandom::new(), msg.as_bytes()).unwrap();
    format!("{msg}.{}", b64.encode(sig.as_ref()))
}

/// Login pela conta da organização: pedido de entrada com nome e e-mail
/// conferidos pelo provedor, aprovação, entrada direta depois, token
/// repetido recusado, domínio fora da lista e "só pela conta da organização".
#[test]
fn organization_sso_login() {
    use elo_proto::ctrl::{Manage, Registration, SsoConfig};
    let port = 33000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-sso-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _srv = Server(Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(500));
    let cfg = ServerCfg { address: format!("127.0.0.1:{port}"), tls: false, pin: String::new() };
    let setup = read_file(&dir.join("primeiro-acesso.txt"));
    let code = setup.split_whitespace().find(|w| w.len() == 9 && w.contains('-')).expect("código no arquivo").to_string();
    let (issuer, kp) = fake_idp();

    let admin = client::start(cfg.clone(), [71u8; 32], "Notebook da Ana".into());
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    admin.tx.send(client::Command::Login { user: "ana".into(), password: "s3nha-da-ana".into(), setup: Some(code), name: "Ana".into() }).unwrap();
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::LoggedIn { .. })).is_some());
    // Provedor que não responde é recusado na hora de configurar.
    admin.tx.send(client::Command::Manage(Manage::SetSso(SsoConfig { issuer: "http://127.0.0.1:9".into(), client_id: "elo-app".into(), ..Default::default() }))).unwrap();
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::Error(m) if m.contains("provedor"))).is_some());
    let sso = SsoConfig { issuer: issuer.clone(), client_id: "elo-app".into(), domains: vec!["empresa.com.br".into()], label: "Entrar com a Empresa".into(), only_sso: true, ..Default::default() };
    admin.tx.send(client::Command::Manage(Manage::SetSso(sso.clone()))).unwrap();
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::Org(i) if i.sso.issuer == issuer)).is_some(), "configuração não chegou");

    // Funcionária do suporte: o botão aparece; o login vira pedido de entrada.
    let login = |c: &client::Control, sub: &str, email: &str| -> Event {
        c.tx.send(client::Command::SsoStart).unwrap();
        let Some(Event::Sso(s)) = wait(&c.rx, 10, |e| matches!(e, Event::Sso(_))) else { panic!("sem dados do provedor") };
        assert_eq!((s.authorize.as_str(), s.client_id.as_str()), (format!("{issuer}/auth").as_str(), "elo-app"));
        c.tx.send(client::Command::SsoLogin { id_token: id_token(&kp, &issuer, sub, email, &s.nonce) }).unwrap();
        wait(&c.rx, 10, |e| matches!(e, Event::Pending { .. } | Event::LoggedIn { .. } | Event::AuthError(_))).expect("sem resposta ao login")
    };
    let duda = client::start(cfg.clone(), [72u8; 32], "Notebook da Duda".into());
    assert!(wait(&duda.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    let Some(Event::Features(f)) = wait(&duda.rx, 5, |e| matches!(e, Event::Features(_))) else { panic!("sem recursos") };
    assert!(f.contains(&"sso=Entrar com a Empresa".to_string()), "{f:?}");
    let got = login(&duda, "duda-1", "Duda@Empresa.com.br");
    assert!(matches!(&got, Event::Pending { user, name, .. } if user == "duda@empresa.com.br" && name == "Duda Reis"), "{got:?}");
    assert!(wait(&admin.rx, 5, |e| matches!(e, Event::Org(i) if i.requests.iter().any(|r| r.user == "duda@empresa.com.br" && r.sso))).is_some());
    admin.tx.send(client::Command::Manage(Manage::Approve { user: "duda@empresa.com.br".into(), admin: false })).unwrap();
    assert!(wait(&duda.rx, 10, |e| matches!(e, Event::LoggedIn { user, .. } if user == "duda@empresa.com.br")).is_some(), "aprovada e não entrou");

    // Outro computador da mesma pessoa: entra direto.
    let duda2 = client::start(cfg.clone(), [73u8; 32], "Desktop da Duda".into());
    assert!(wait(&duda2.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    assert!(matches!(login(&duda2, "duda-1", "duda@empresa.com.br"), Event::LoggedIn { .. }));
    // Token repetido (nonce já usado) e e-mail de fora.
    duda2.tx.send(client::Command::SsoLogin { id_token: id_token(&kp, &issuer, "duda-1", "duda@empresa.com.br", "qualquer") }).unwrap();
    assert!(wait(&duda2.rx, 10, |e| matches!(e, Event::AuthError(m) if m.contains("conexão"))).is_some());
    let intruso = client::start(cfg.clone(), [74u8; 32], "Intruso".into());
    assert!(wait(&intruso.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    assert!(matches!(login(&intruso, "x-9", "x@gmail.com"), Event::AuthError(m) if m.contains("domínio")));
    // Só pela conta da organização: pedido com senha recusado.
    intruso.tx.send(client::Command::Register(Registration { name: "Fulano Tal".into(), email: "fulano@empresa.com.br".into(), phone: String::new(), password: "s3nha-boa".into(), key: String::new() })).unwrap();
    assert!(wait(&intruso.rx, 5, |e| matches!(e, Event::Error(m) if m.contains("só pela conta"))).is_some());

    // Aprovação automática: quem é do domínio já entra.
    admin.tx.send(client::Command::Manage(Manage::SetSso(SsoConfig { auto_approve: true, ..sso }))).unwrap();
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::Org(i) if i.sso.auto_approve)).is_some());
    let edu = client::start(cfg.clone(), [75u8; 32], "Notebook do Edu".into());
    assert!(wait(&edu.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    assert!(matches!(login(&edu, "edu-2", "edu@empresa.com.br"), Event::LoggedIn { user, .. } if user == "edu@empresa.com.br"));

    std::thread::sleep(Duration::from_millis(300));
    let log = read_file(&dir.join("organizacao.jsonl"));
    for ev in ["sso_configurado", "login_sso", "sso_recusado", "aprovado"] {
        assert!(log.contains(&format!("\"evento\":\"{ev}\"")), "falta {ev} no registro:\n{log}");
    }
    for c in [&admin, &duda, &duda2, &intruso, &edu] {
        let _ = c.tx.send(client::Command::Quit);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Senha errada repetida bloqueia só quem errou: o dono, de outro computador,
/// continua entrando, e errar e desistir no meio também conta.
#[test]
fn wrong_passwords_lock_only_who_tried() {
    if !test_screen() {
        return;
    }
    session::AUDIO_ON_START.store(false, std::sync::atomic::Ordering::Relaxed);
    let port = 30000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-bloqueio-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _srv = Server(Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(500));
    let cfg = ServerCfg { address: format!("127.0.0.1:{port}"), tls: false, pin: String::new() };
    let host = client::start(cfg.clone(), [21u8; 32], "Anfitrião".into());
    let attacker = client::start(cfg.clone(), [22u8; 32], "Atacante".into());
    let owner = client::start(cfg.clone(), [23u8; 32], "Dono".into());
    let Some(Event::Online { id: host_id }) = wait(&host.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!() };
    let Some(Event::Online { id: attacker_id }) = wait(&attacker.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!() };
    let Some(Event::Online { id: owner_id }) = wait(&owner.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!() };
    // Uma tentativa: devolve se a sessão abriu.
    let attempt = |who: &client::Control, who_id: &str, pw: &str| -> bool {
        who.tx.send(client::Command::Connect { target: host_id.clone() }).unwrap();
        let Some(Event::SessionReady { session: s, secret, .. }) = wait(&who.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
        let Some(Event::Incoming { from_id, .. }) = wait(&host.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
        let (htx, _hrx) = channel();
        let opt = HostOptions { passwords: vec!["certa-123".into()], name: "Anfitrião".into(), downloads: dir.join("r"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: false, id: host_id.clone(), tech_ca: None, support_code: String::new(), support_tech: String::new(), techs_direct: false, file_roots: Vec::new() };
        let hh = session::host(cfg.clone(), s, secret, from_id, "x".into(), opt, htx);
        let (vtx, vrx) = channel();
        let vh = session::viewer(cfg.clone(), s, secret, pw.into(), who_id.into(), "x".into(), dir.join("b"), Arc::new(Mutex::new(Remote::default())), vtx, host_id.clone(), None);
        let r = wait(&vrx, 15, |e| matches!(e, ViewerEvent::Connected { .. } | ViewerEvent::Ended(_)));
        vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        hh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(200));
        matches!(r, Some(ViewerEvent::Connected { .. }))
    };
    for _ in 0..5 {
        assert!(!attempt(&attacker, &attacker_id, "errada"));
    }
    assert!(!attempt(&attacker, &attacker_id, "certa-123"), "quem errou 5 vezes devia estar bloqueado");
    assert!(attempt(&owner, &owner_id, "certa-123"), "o dono, de outro computador, devia entrar");
    for c in [&host, &attacker, &owner] {
        let _ = c.tx.send(client::Command::Quit);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Chave dos técnicos: o administrador cria a chave e aprova um técnico; o
/// computador da empresa (com a chave do convite) aceita o pedido dele como
/// verificado e recusa o de um técnico que ninguém aprovou.
#[test]
fn only_approved_techs_reach_company_computers() {
    use elo_proto::cert;
    use elo_proto::ctrl::Manage;
    if !test_screen() {
        return;
    }
    session::AUDIO_ON_START.store(false, std::sync::atomic::Ordering::Relaxed);
    let port = 31000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-chave-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _srv = Server(Command::new(env!("CARGO_BIN_EXE_elo-server")).args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls"]).spawn().unwrap());
    std::thread::sleep(Duration::from_millis(500));
    let cfg = ServerCfg { address: format!("127.0.0.1:{port}"), tls: false, pin: String::new() };
    let setup = read_file(&dir.join("primeiro-acesso.txt"));
    let code = setup.split_whitespace().find(|w| w.len() == 9 && w.contains('-')).unwrap().to_string();
    let tech = |seed: u8, secret: &[u8; 32]| client::start_with(cfg.clone(), [seed; 32], format!("Técnico {seed}"), client::Identity { access: String::new(), company: None, tech_token: None, tech_key: cert::to_hex(&cert::public_of(secret)) });

    // Administrador: entra, cria a chave dos técnicos e os técnicos.
    let (admin_key, ca) = (cert::new_secret(), cert::new_secret());
    let admin = tech(41, &admin_key);
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    admin.tx.send(client::Command::Login { user: "ana".into(), password: "s3nha-da-ana".into(), setup: Some(code), name: "Ana".into() }).unwrap();
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::LoggedIn { .. })).is_some());
    admin.tx.send(client::Command::Manage(Manage::SetCa { public: cert::to_hex(&cert::public_of(&ca)) })).unwrap();
    for u in ["beto", "caio"] {
        admin.tx.send(client::Command::Manage(Manage::CreateTech { user: u.into(), name: u.to_uppercase(), password: format!("s3nha-do-{u}"), admin: false })).unwrap();
    }
    admin.tx.send(client::Command::Manage(Manage::CreateCompany { name: "Clínica".into() })).unwrap();
    let Some(Event::Overview(o)) = wait(&admin.rx, 10, |e| matches!(e, Event::Overview(o) if !o.ca.is_empty() && o.techs.len() == 3 && !o.companies.is_empty())) else { panic!("painel sem chave, técnicos ou empresa") };
    let company = o.companies[0].clone();

    // Beto e Caio entram, cada um com a chave do próprio app.
    let (beto_key, caio_key) = (cert::new_secret(), cert::new_secret());
    let beto = tech(42, &beto_key);
    let caio = tech(43, &caio_key);
    for (c, u) in [(&beto, "beto"), (&caio, "caio")] {
        assert!(wait(&c.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
        c.tx.send(client::Command::Login { user: u.into(), password: format!("s3nha-do-{u}"), setup: None, name: String::new() }).unwrap();
        assert!(wait(&c.rx, 10, |e| matches!(e, Event::LoggedIn { .. })).is_some());
    }
    // O administrador aprova só o Beto (a chave que o painel mostra).
    let beto_pub = cert::to_hex(&cert::public_of(&beto_key));
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::Overview(o) if o.techs.iter().any(|t| t.user == "beto" && t.keys.iter().any(|k| k.key == beto_pub)))).is_some(), "a chave do Beto não chegou ao painel");
    let signed = cert::issue(&ca, cert::TechCert { user: "beto".into(), name: "Beto".into(), key: cert::public_of(&beto_key), expires: u64::MAX });
    admin.tx.send(client::Command::Manage(Manage::Certify { user: "beto".into(), cert: signed.to_text() })).unwrap();
    // Certificado de outra chave dos técnicos é recusado pelo servidor.
    let forged = cert::issue(&cert::new_secret(), cert::TechCert { user: "caio".into(), name: "Caio".into(), key: cert::public_of(&caio_key), expires: u64::MAX });
    admin.tx.send(client::Command::Manage(Manage::Certify { user: "caio".into(), cert: forged.to_text() })).unwrap();
    assert!(wait(&admin.rx, 5, |e| matches!(e, Event::Error(m) if m.contains("não confere"))).is_some());
    let Some(Event::Overview(bo)) = wait(&beto.rx, 10, |e| matches!(e, Event::Overview(o) if o.me.keys.iter().any(|k| !k.cert.is_empty()))) else { panic!("o Beto não recebeu o certificado") };
    let beto_cert = cert::SignedCert::from_text(&bo.me.keys.iter().find(|k| k.key == beto_pub).unwrap().cert).unwrap();

    // Computador da empresa: convite com a chave dos técnicos.
    let cli = client::start_with(cfg.clone(), [44u8; 32], "Recepção".into(), client::Identity { access: String::new(), company: Some((company.id.clone(), company.key.clone())), tech_token: None, tech_key: String::new() });
    let Some(Event::Online { id: cli_id }) = wait(&cli.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!() };
    let Some(Event::Company { ca: announced, .. }) = wait(&cli.rx, 10, |e| matches!(e, Event::Company { .. })) else { panic!("sem empresa") };
    assert_eq!(announced, cert::to_hex(&cert::public_of(&ca)));
    let ca_pub = cert::public_of(&ca);

    // Uma tentativa de acesso: `pw` (vazio = pedir acesso), o que o aparelho
    // tem (senha fixa, código na tela, vinculado) e o código digitado.
    #[derive(Debug)]
    enum Outcome {
        Asked(Option<String>, String),
        Direct(Option<String>),
        Refused(String),
    }
    #[derive(Clone, Copy)]
    struct Try<'a> {
        pw: &'a str,
        host_pw: &'a str,
        host_code: &'a str,
        host_tech: &'a str,
        direct: bool,
        code: Option<&'a str>,
    }
    let plain = Try { pw: "", host_pw: "", host_code: "", host_tech: "", direct: false, code: None };
    let attempt = |who: &client::Control, my_id: &str, credential: Option<elo_proto::secure::Credential>, t: &Try| {
        who.tx.send(client::Command::Connect { target: cli_id.clone() }).unwrap();
        let Some(Event::SessionReady { session: s, secret, .. }) = wait(&who.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
        let Some(Event::Incoming { from_id, from_name, .. }) = wait(&cli.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
        let (htx, hrx) = channel();
        let passwords = if t.host_pw.is_empty() { Vec::new() } else { vec![t.host_pw.into()] };
        let opt = HostOptions { passwords, name: "Recepção".into(), downloads: dir.join("r"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: false, id: cli_id.clone(), tech_ca: Some(ca_pub), support_code: t.host_code.into(), support_tech: t.host_tech.into(), techs_direct: t.direct, file_roots: Vec::new() };
        let hh = session::host(cfg.clone(), s, secret, from_id, from_name, opt, htx);
        let (vtx, vrx) = channel();
        let vh = session::viewer_with_code(cfg.clone(), s, secret, t.pw.into(), my_id.into(), "x".into(), dir.join("b"), Arc::new(Mutex::new(Remote::default())), vtx, cli_id.clone(), credential, t.code.map(String::from));
        let host_ev = wait(&hrx, 14, |e| matches!(e, HostEvent::Ask { .. } | HostEvent::Started { .. }));
        let end = if host_ev.is_some() { None } else { wait(&vrx, 4, |e| matches!(e, ViewerEvent::Ended(_))) };
        vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        hh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(300));
        match (host_ev, end) {
            (Some(HostEvent::Ask { verified, from_name, .. }), _) => Outcome::Asked(verified, from_name),
            (Some(HostEvent::Started { verified, .. }), _) => Outcome::Direct(verified),
            (_, Some(ViewerEvent::Ended(r))) => Outcome::Refused(r),
            _ => panic!("nem pedido, nem entrada, nem fim"),
        }
    };
    let beto_cred = || Some(elo_proto::secure::Credential { secret: beto_key, cert: beto_cert.to_bytes() });
    // IDs dos técnicos (o mesmo token devolve o mesmo ID).
    let beto_ctl_id = client::probe(&cfg, &[42u8; 32], "Técnico 42").unwrap();
    let caio_ctl_id = client::probe(&cfg, &[43u8; 32], "Técnico 43").unwrap();
    let Outcome::Asked(verified, name) = attempt(&beto, &beto_ctl_id, beto_cred(), &plain) else { panic!("o pedido do Beto devia aparecer") };
    assert_eq!(verified.as_deref(), Some("Beto"));
    assert_eq!(name, "Beto (técnico)");
    let Outcome::Refused(reason) = attempt(&caio, &caio_ctl_id, None, &plain) else { panic!("o pedido do Caio (não aprovado) não devia aparecer") };
    assert!(reason.contains("aprovados"), "{reason}");
    // Certificado do Beto com a chave do Caio: a assinatura da sessão não bate.
    let Outcome::Refused(_) = attempt(&caio, &caio_ctl_id, Some(elo_proto::secure::Credential { secret: caio_key, cert: beto_cert.to_bytes() }), &plain) else { panic!("certificado alheio não devia passar") };

    // Senha fixa: sozinha não basta num aparelho da empresa.
    let fixed = Try { pw: "s3nha-fixa", host_pw: "s3nha-fixa", ..plain };
    let Outcome::Refused(reason) = attempt(&caio, &caio_ctl_id, None, &fixed) else { panic!("senha sem técnico aprovado não devia entrar") };
    assert!(reason.contains("aprovados"), "{reason}");
    let Outcome::Direct(verified) = attempt(&beto, &beto_ctl_id, beto_cred(), &fixed) else { panic!("o Beto com a senha devia entrar") };
    assert_eq!(verified.as_deref(), Some("Beto"));

    // "Solicitar suporte": o aparelho recebe o código, o técnico acha o aparelho por ele.
    cli.tx.send(client::Command::SupportCode).unwrap();
    let Some(Event::SupportCode { code, .. }) = wait(&cli.rx, 5, |e| matches!(e, Event::SupportCode { .. })) else { panic!("sem código de suporte") };
    assert_eq!(code.len(), 6);
    beto.tx.send(client::Command::FindSupport(format!("{} {}", &code[..3], &code[3..]))).unwrap();
    let Some(Event::SupportFound { id, .. }) = wait(&beto.rx, 5, |e| matches!(e, Event::SupportFound { .. })) else { panic!("o código não achou o aparelho") };
    assert_eq!(id, cli_id);
    // Vale uma vez.
    beto.tx.send(client::Command::FindSupport(code.clone())).unwrap();
    assert!(wait(&beto.rx, 5, |e| matches!(e, Event::Error(m) if m.contains("não encontrado"))).is_some());
    // Com o código certo o Beto entra sem aceite; com outro, cai no aceite.
    let with_code = Try { host_code: &code, code: Some(&code), ..plain };
    let Outcome::Direct(verified) = attempt(&beto, &beto_ctl_id, beto_cred(), &with_code) else { panic!("o código devia dispensar o aceite") };
    assert_eq!(verified.as_deref(), Some("Beto"));
    let Outcome::Asked(..) = attempt(&beto, &beto_ctl_id, beto_cred(), &Try { code: Some("000000"), ..with_code }) else { panic!("código errado devia pedir aceite") };
    // O código não serve para quem não foi aprovado.
    let Outcome::Refused(_) = attempt(&caio, &caio_ctl_id, None, &with_code) else { panic!("o Caio não devia entrar com o código") };

    // Código do técnico: o Beto gera e passa; a pessoa digita no aparelho.
    // O aviso vai só para o Beto (não para todos os técnicos).
    beto.tx.send(client::Command::TechCode).unwrap();
    let Some(Event::TechCode { code: tc, .. }) = wait(&beto.rx, 5, |e| matches!(e, Event::TechCode { .. })) else { panic!("sem código do técnico") };
    assert_eq!(tc.len(), 6);
    cli.tx.send(client::Command::ClaimTechCode { code: format!("{} {}", &tc[..3], &tc[3..]), message: "a impressora parou".into() }).unwrap();
    let Some(Event::TechClaimed { code: claimed, user, name }) = wait(&cli.rx, 5, |e| matches!(e, Event::TechClaimed { .. })) else { panic!("o aparelho não recebeu o técnico do código") };
    assert_eq!((claimed.as_str(), user.as_str(), name.as_str()), (tc.as_str(), "beto", "BETO"));
    let Some(Event::SupportFound { id, code: found, .. }) = wait(&beto.rx, 5, |e| matches!(e, Event::SupportFound { .. })) else { panic!("o Beto não foi avisado") };
    assert_eq!((id.as_str(), found.as_str()), (cli_id.as_str(), tc.as_str()));
    assert!(wait(&caio.rx, 1, |e| matches!(e, Event::SupportFound { .. })).is_none(), "o aviso foi para outro técnico");
    assert!(wait(&admin.rx, 1, |e| matches!(e, Event::SupportFound { .. })).is_none(), "o aviso foi para outro técnico");
    // Vale uma vez.
    cli.tx.send(client::Command::ClaimTechCode { code: tc.clone(), message: String::new() }).unwrap();
    assert!(wait(&cli.rx, 5, |e| matches!(e, Event::Error(m) if m.contains("não encontrado"))).is_some());
    // O Beto entra sem aceite com o código dele; o código não serve a outro técnico.
    let by_tech = Try { host_code: &tc, host_tech: "beto", code: Some(&tc), ..plain };
    let Outcome::Direct(verified) = attempt(&beto, &beto_ctl_id, beto_cred(), &by_tech) else { panic!("o código do técnico devia dispensar o aceite") };
    assert_eq!(verified.as_deref(), Some("Beto"));
    let Outcome::Asked(..) = attempt(&beto, &beto_ctl_id, beto_cred(), &Try { host_tech: "caio", ..by_tech }) else { panic!("código de outro técnico devia pedir aceite") };

    // Aparelho vinculado à empresa: qualquer técnico aprovado entra direto.
    let linked = Try { direct: true, ..plain };
    let Outcome::Direct(verified) = attempt(&beto, &beto_ctl_id, beto_cred(), &linked) else { panic!("aparelho vinculado devia dispensar o aceite") };
    assert_eq!(verified.as_deref(), Some("Beto"));
    let Outcome::Refused(_) = attempt(&caio, &caio_ctl_id, None, &linked) else { panic!("vinculado não abre para quem não foi aprovado") };
    for c in [&admin, &beto, &caio, &cli] {
        let _ = c.tx.send(client::Command::Quit);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pedido HTTP simples (uma conexão por pedido): (status, cabeçalhos em minúsculas, corpo).
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
    use std::io::{Read, Write};
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    c.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    c.read_to_string(&mut out).unwrap();
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, head.to_ascii_lowercase(), body.to_string())
}

/// Painel no navegador: na mesma porta dos apps, só administradores entram,
/// as ações exigem o cabeçalho do painel e a verificação de versão nova usa o
/// manifesto assinado (o de teste, assinado com a chave real).
#[test]
fn web_panel_for_admins() {
    use elo_proto::ctrl::Manage;
    // Manifesto de atualização servido localmente.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let manifest = format!("http://127.0.0.1:{}/latest.json", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        for s in l.incoming().flatten() {
            let mut r = std::io::BufReader::new(s);
            let mut line = String::new();
            let _ = r.read_line(&mut line);
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) <= 2 {
                    break;
                }
            }
            let body: &[u8] = if line.contains("/latest.json.sig") {
                include_bytes!("../../elo/src/testdata/latest.json.sig")
            } else if line.contains("/latest.json") {
                include_bytes!("../../elo/src/testdata/latest.json")
            } else {
                b""
            };
            let mut s = r.into_inner();
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(body);
        }
    });
    let port = 34000 + (std::process::id() % 1000) as u16;
    let dir = std::env::temp_dir().join(format!("elo-e2e-painel-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    let _srv = Server(
        Command::new(env!("CARGO_BIN_EXE_elo-server"))
            .args(["--listen", &format!("127.0.0.1:{port}"), "--data", dir.to_str().unwrap(), "--no-tls", "--atualizacao", "avisar"])
            .env("ELO_UPDATE_URL", &manifest)
            .spawn()
            .unwrap(),
    );
    std::thread::sleep(Duration::from_millis(500));

    // Sonda de saúde: o próprio computador vê as sessões; atrás de proxy, não.
    let (st, _, body) = http(port, "GET", "/saude", &[], "");
    assert_eq!(st, 200);
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["sessoes_ativas"], 0);
    assert_eq!(v["versao"], env!("CARGO_PKG_VERSION"));
    let (_, _, body) = http(port, "GET", "/saude", &[("X-Forwarded-For", "203.0.113.9")], "");
    assert!(serde_json::from_str::<serde_json::Value>(&body).unwrap().get("sessoes_ativas").is_none(), "{body}");

    // A raiz leva ao painel; a página tem política de conteúdo restrita.
    let (st, head, _) = http(port, "GET", "/", &[("Accept", "text/html")], "");
    assert_eq!(st, 302);
    assert!(head.contains("location: /painel/"), "{head}");
    let (st, head, body) = http(port, "GET", "/painel/", &[], "");
    assert_eq!(st, 200);
    assert!(head.contains("content-security-policy: default-src 'none'"), "{head}");
    assert!(body.contains("/painel/app.js"));
    assert_eq!(http(port, "GET", "/painel/api/estado", &[], "").0, 401);

    // Administrador e um técnico comum.
    let cfg = ServerCfg { address: format!("127.0.0.1:{port}"), tls: false, pin: String::new() };
    let setup = read_file(&dir.join("primeiro-acesso.txt"));
    let code = setup.split_whitespace().find(|w| w.len() == 9 && w.contains('-')).expect("código no arquivo").to_string();
    let admin = client::start(cfg.clone(), [81u8; 32], "Notebook da Ana".into());
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::Online { .. })).is_some());
    admin.tx.send(client::Command::Login { user: "ana".into(), password: "s3nha-da-ana".into(), setup: Some(code), name: "Ana".into() }).unwrap();
    assert!(wait(&admin.rx, 10, |e| matches!(e, Event::LoggedIn { .. })).is_some());
    admin.tx.send(client::Command::Manage(Manage::CreateTech { user: "beto".into(), name: "Beto".into(), password: "s3nha-do-beto".into(), admin: false })).unwrap();
    assert!(wait(&admin.rx, 5, |e| matches!(e, Event::Overview(o) if o.techs.len() == 2)).is_some(), "técnico não criado");
    // O WebSocket dos apps segue funcionando na mesma porta.
    let ws = client::start(ServerCfg { address: format!("ws://127.0.0.1:{port}/"), tls: false, pin: String::new() }, [82u8; 32], "Recepção".into());
    assert!(wait(&ws.rx, 10, |e| matches!(e, Event::Online { .. })).is_some(), "WebSocket não conectou");

    let json = [("Content-Type", "application/json"), ("X-Elo-Painel", "1")];
    let login = |user: &str, pw: &str| http(port, "POST", "/painel/api/entrar", &json, &serde_json::json!({ "usuario": user, "senha": pw }).to_string());
    // Sem o cabeçalho do painel (formulário de outro site): recusado.
    assert_eq!(http(port, "POST", "/painel/api/entrar", &[("Content-Type", "application/json")], r#"{"usuario":"ana","senha":"s3nha-da-ana"}"#).0, 403);
    assert_eq!(login("ana", "senha-errada").0, 401);
    assert_eq!(login("beto", "s3nha-do-beto").0, 401, "técnico comum não entra no painel");
    let (st, head, _) = login("ANA", "s3nha-da-ana");
    assert_eq!(st, 200);
    assert!(head.contains("httponly") && head.contains("samesite=strict"), "{head}");
    assert!(!head.contains("; secure"), "http no próprio computador: sem Secure");
    let cookie = head.lines().find_map(|l| l.strip_prefix("set-cookie: ")).unwrap().split(';').next().unwrap().to_string();
    // Atrás de um proxy https (Cloudflare), o cookie é Secure.
    let (_, head, _) = http(port, "POST", "/painel/api/entrar", &[json[0], json[1], ("X-Forwarded-Proto", "https"), ("X-Forwarded-For", "203.0.113.9")], r#"{"usuario":"ana","senha":"s3nha-da-ana"}"#);
    assert!(head.contains("; secure"), "{head}");

    let auth = [("Cookie", cookie.as_str())];
    let (st, _, body) = http(port, "GET", "/painel/api/estado", &auth, "");
    assert_eq!(st, 200, "{body}");
    let e: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(e["usuario"], "ana");
    let names: Vec<&str> = e["online"].as_array().unwrap().iter().filter_map(|d| d["nome"].as_str()).collect();
    assert!(names.contains(&"Notebook da Ana") && names.contains(&"Recepção"), "{names:?}");
    let techs = e["tecnicos"].as_array().unwrap();
    assert!(techs.iter().any(|t| t["usuario"] == "ana" && t["admin"] == true && t["online"] == true), "{techs:?}");
    assert_eq!(e["servidor"]["tls"], "desligado");
    assert_eq!(e["atualizacao"]["modo"], "avisar");

    // Ações sem o cabeçalho do painel: recusadas mesmo com o cookie.
    assert_eq!(http(port, "POST", "/painel/api/verificar", &auth, "{}").0, 403);
    let act = [auth[0], json[0], json[1]];
    let (st, _, body) = http(port, "POST", "/painel/api/verificar", &act, "{}");
    assert_eq!(st, 200, "{body}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["disponivel"], "9.9.9");
    let (_, _, body) = http(port, "GET", "/painel/api/estado", &auth, "");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["atualizacao"]["disponivel"], "9.9.9");
    // Só avisando: o painel não instala.
    assert_eq!(http(port, "POST", "/painel/api/atualizar", &act, "{}").0, 400);

    assert_eq!(http(port, "POST", "/painel/api/sair", &act, "{}").0, 200);
    assert_eq!(http(port, "GET", "/painel/api/estado", &auth, "").0, 401, "o cookie devia ter saído");

    let log = read_file(&dir.join("organizacao.jsonl"));
    assert!(log.contains("\"painel_entrada\"") && log.contains("\"painel_recusado\""), "{log}");
    admin.tx.send(client::Command::Quit).unwrap();
    ws.tx.send(client::Command::Quit).unwrap();
    drop(_srv);
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Uma janela para cada tela": o anfitrião manda a tela escolhida e as
/// outras ao mesmo tempo, e a entrada de cada janela vai para a tela dela.
/// Precisa de duas telas no `DISPLAY` (ex.: `xrandr --setmonitor` num Xephyr).
#[test]
fn one_window_per_screen() {
    if !test_screen() {
        return;
    }
    session::AUDIO_ON_START.store(false, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("elo-e2e-multitela-{}", std::process::id()));
    let bg = elo_server::Background::start(elo_server::Config { listen: "127.0.0.1:0".into(), data: dir.clone(), tls: elo_server::Tls::SelfSigned, retention_days: 90, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::Off }).unwrap();
    let cfg = ServerCfg { address: format!("127.0.0.1:{}", bg.local_addr.port()), tls: true, pin: bg.fingerprint.clone().unwrap() };
    let host = client::start(cfg.clone(), [11u8; 32], "Anfitrião".into());
    let viewer = client::start(cfg.clone(), [12u8; 32], "Visualizador".into());
    let Some(Event::Online { id: host_id }) = wait(&host.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("anfitrião offline") };
    let Some(Event::Online { id: viewer_id }) = wait(&viewer.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("visualizador offline") };
    viewer.tx.send(client::Command::Connect { target: host_id.clone() }).unwrap();
    let Some(Event::SessionReady { session: vs, secret: vsec, .. }) = wait(&viewer.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
    let Some(Event::Incoming { session: hs, secret: hsec, from_id, .. }) = wait(&host.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
    let (htx, _hrx) = channel();
    let opt = HostOptions { passwords: vec!["s3nha-telas".into()], name: "Anfitrião".into(), downloads: dir.join("recebidos"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: false, id: host_id.clone(), tech_ca: None, support_code: String::new(), support_tech: String::new(), techs_direct: false, file_roots: Vec::new() };
    let _hh = session::host(cfg.clone(), hs, hsec, from_id, "Visualizador".into(), opt, htx);
    let remote = Arc::new(Mutex::new(Remote::default()));
    let (vtx, vrx) = channel();
    let vh = session::viewer(cfg, vs, vsec, "s3nha-telas".into(), viewer_id, "Visualizador".into(), dir.join("baixados"), remote.clone(), vtx, host_id, None);
    let Some(ViewerEvent::Connected { monitors, .. }) = wait(&vrx, 15, |e| matches!(e, ViewerEvent::Connected { .. })) else { panic!("não conectou") };
    let Some(ViewerEvent::Features(f)) = wait(&vrx, 5, |e| matches!(e, ViewerEvent::Features(_))) else { panic!("sem recursos") };
    assert!(f.iter().any(|x| x == "multitela"), "{f:?}");
    if monitors.len() < 2 {
        eprintln!("só uma tela no DISPLAY: o resto do teste foi pulado");
        return;
    }
    let until = |what: &str, f: &dyn Fn(&Remote) -> bool| {
        let end = Instant::now() + Duration::from_secs(15);
        while !f(&remote.lock().unwrap()) {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    until("a tela principal não chegou", &|r| r.dec.w == monitors[0].width && r.dec.h == monitors[0].height);
    // A segunda tela numa janela à parte: chega junto, com o tamanho dela.
    vh.cmd.send(session::Cmd::Split(vec![1])).unwrap();
    until("a segunda tela não chegou", &|r| r.extra.get(&1).is_some_and(|s| s.version > 0 && s.dec.w == monitors[1].width && s.dec.h == monitors[1].height));
    // O mouse da janela da segunda tela anda nela (posição relativa a ela).
    vh.cmd.send(session::Cmd::InputOn(1, elo_proto::msg::Input::MouseMove { x: 21, y: 13 })).unwrap();
    until("o cursor não foi para a segunda tela", &|r| r.extra.get(&1).is_some_and(|s| s.cursor == Some((21, 13))));
    // A principal continua recebendo a dela (o cursor saiu dela).
    vh.cmd.send(session::Cmd::Input(elo_proto::msg::Input::MouseMove { x: 30, y: 40 })).unwrap();
    until("o cursor não voltou para a principal", &|r| r.cursor == Some((30, 40)));
    let v = remote.lock().unwrap().version;
    vh.cmd.send(session::Cmd::Refresh).unwrap();
    until("a principal parou", &|r| r.version > v);
    // Fechou a janela: a segunda tela deixa de vir.
    vh.cmd.send(session::Cmd::Split(Vec::new())).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    remote.lock().unwrap().extra.clear();
    std::thread::sleep(Duration::from_millis(800));
    assert!(remote.lock().unwrap().extra.is_empty(), "a segunda tela continuou vindo");
    vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// GNOME no Wayland: o anfitrião captura e controla pelo Mutter, sem a janela
/// do sistema pedindo para compartilhar (antes o acesso ficava em
/// "Conectando…" esperando alguém clicar lá). Só roda dentro de um GNOME
/// (`ELO_E2E_GNOME=1`, ex.: `gnome-shell --headless` com dois monitores).
#[test]
fn gnome_wayland_without_asking() {
    if std::env::var("ELO_E2E_GNOME").is_err() {
        eprintln!("fora de um GNOME de teste: pulado");
        return;
    }
    session::AUDIO_ON_START.store(false, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("elo-e2e-gnome-{}", std::process::id()));
    let bg = elo_server::Background::start(elo_server::Config { listen: "127.0.0.1:0".into(), data: dir.clone(), tls: elo_server::Tls::SelfSigned, retention_days: 90, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::Off }).unwrap();
    let cfg = ServerCfg { address: format!("127.0.0.1:{}", bg.local_addr.port()), tls: true, pin: bg.fingerprint.clone().unwrap() };
    let host = client::start(cfg.clone(), [21u8; 32], "Anfitrião".into());
    let viewer = client::start(cfg.clone(), [22u8; 32], "Visualizador".into());
    let Some(Event::Online { id: host_id }) = wait(&host.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("anfitrião offline") };
    let Some(Event::Online { id: viewer_id }) = wait(&viewer.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("visualizador offline") };
    viewer.tx.send(client::Command::Connect { target: host_id.clone() }).unwrap();
    let Some(Event::SessionReady { session: vs, secret: vsec, .. }) = wait(&viewer.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
    let Some(Event::Incoming { session: hs, secret: hsec, from_id, .. }) = wait(&host.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
    let (htx, _hrx) = channel();
    let opt = HostOptions { passwords: vec!["s3nha-gnome".into()], name: "Anfitrião".into(), downloads: dir.join("recebidos"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: false, id: host_id.clone(), tech_ca: None, support_code: String::new(), support_tech: String::new(), techs_direct: false, file_roots: Vec::new() };
    let _hh = session::host(cfg.clone(), hs, hsec, from_id, "Visualizador".into(), opt, htx);
    let remote = Arc::new(Mutex::new(Remote::default()));
    let (vtx, vrx) = channel();
    let vh = session::viewer(cfg, vs, vsec, "s3nha-gnome".into(), viewer_id, "Visualizador".into(), dir.join("baixados"), remote.clone(), vtx, host_id, None);
    // Sem ninguém clicando nada: conecta sozinho.
    let secs = std::env::var("ELO_E2E_ESPERA").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
    let monitors = match wait(&vrx, secs, |e| matches!(e, ViewerEvent::Connected { .. } | ViewerEvent::Ended(_))) {
        Some(ViewerEvent::Connected { monitors, .. }) => monitors,
        Some(ViewerEvent::Ended(r)) => panic!("encerrou: {r}"),
        _ => panic!("não conectou (o sistema pediu para compartilhar?)"),
    };
    assert_eq!(monitors.len(), 2, "{monitors:?}");
    let until = |what: &str, f: &dyn Fn(&Remote) -> bool| {
        let end = Instant::now() + Duration::from_secs(15);
        while !f(&remote.lock().unwrap()) {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    until("a primeira tela não chegou", &|r| r.version > 0 && r.dec.w == monitors[0].width && r.dec.h == monitors[0].height);
    vh.cmd.send(session::Cmd::Split(vec![1])).unwrap();
    until("a segunda tela não chegou", &|r| r.extra.get(&1).is_some_and(|s| s.version > 0 && s.dec.w == monitors[1].width && s.dec.h == monitors[1].height));
    // O mouse anda na segunda tela: o cursor (desenhado na imagem) aparece onde foi.
    let area = |r: &Remote| -> Vec<u8> {
        let s = &r.extra[&1];
        (300..340).flat_map(|y| (500..540).flat_map(move |x| { let i = (y * s.dec.w as usize + x) * 4; [i, i + 1, i + 2] })).map(|i| s.dec.rgba[i]).collect()
    };
    let before = area(&remote.lock().unwrap());
    vh.cmd.send(session::Cmd::InputOn(1, elo_proto::msg::Input::MouseMove { x: 510, y: 310 })).unwrap();
    until("o cursor não apareceu na segunda tela", &|r| area(r) != before);
    // O GNOME fecha a sessão de acesso remoto (tela bloqueada, monitor que
    // some): o Elo percebe, abre outra sozinho e a imagem e o mouse voltam.
    // (Teste só do Linux: o GNOME de teste.)
    #[cfg(target_os = "linux")]
    elo_core::wayland::stop_session_for_test();
    // (Reabre tão rápido que a imagem nem chega a faltar: aviso só se demorar.)
    std::thread::sleep(Duration::from_secs(2));
    let v0 = remote.lock().unwrap().extra[&1].version;
    let before = area(&remote.lock().unwrap());
    vh.cmd.send(session::Cmd::InputOn(1, elo_proto::msg::Input::MouseMove { x: 530, y: 330 })).unwrap();
    until("o mouse não voltou depois de reabrir a sessão", &|r| area(r) != before);
    until("a imagem não voltou depois de reabrir a sessão", &|r| r.extra[&1].version > v0);
    assert!(!matches!(vrx.try_recv(), Ok(ViewerEvent::Ended(_))), "a sessão caiu");
    vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// GNOME de teste: tranca ou destranca a tela pelo logind falso (a extensão
/// elo-teste no barramento de sistema do GNOME isolado liga e desliga o
/// bloqueio do acesso remoto do Mutter, como a tela de bloqueio faz).
#[cfg(target_os = "linux")]
fn fake_logind(method: &str) {
    let bus = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").expect("barramento de sistema do GNOME de teste");
    let path = "/org/freedesktop/login1/session/auto";
    let ok = Command::new("gdbus").env("DBUS_SESSION_BUS_ADDRESS", bus).args(["call", "--session", "--dest", "org.freedesktop.login1", "--object-path", path, "--method", &format!("org.freedesktop.login1.Session.{method}")]).output().is_ok_and(|o| o.status.success());
    assert!(ok, "o logind falso não respondeu a {method} (extensão elo-teste ligada?)");
}

/// GNOME no Wayland com a tela bloqueada: o GNOME não deixa ninguém de fora
/// ver nem controlar a tela. A sessão abre mesmo assim, quem acessa recebe o
/// pedido da senha do usuário de lá e, com a senha certa, a tela desbloqueia
/// e a imagem chega. Também quando a tela bloqueia no meio do acesso.
/// Só no GNOME de teste com o logind falso (`ELO_E2E_GNOME=1` e
/// `ELO_CHKPWD`: onde gravar o conferidor de senha de mentira).
#[cfg(target_os = "linux")]
#[test]
fn gnome_locked_screen_unlocks_with_password() {
    let (Ok(_), Ok(chk)) = (std::env::var("ELO_E2E_GNOME"), std::env::var("ELO_CHKPWD")) else {
        eprintln!("fora de um GNOME de teste com ELO_CHKPWD: pulado");
        return;
    };
    // Usuário "teste" (o do logind falso) com a senha "certa-123".
    std::fs::write(&chk, "#!/bin/sh\n[ \"$1\" = teste ] || exit 9\np=$(head -c 200 | tr -d '\\000')\n[ \"$p\" = certa-123 ] && exit 0\nexit 7\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&chk, std::fs::Permissions::from_mode(0o700)).unwrap();
    fake_logind("Lock");
    session::AUDIO_ON_START.store(false, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("elo-e2e-bloqueio-{}", std::process::id()));
    let bg = elo_server::Background::start(elo_server::Config { listen: "127.0.0.1:0".into(), data: dir.clone(), tls: elo_server::Tls::SelfSigned, retention_days: 90, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::Off }).unwrap();
    let cfg = ServerCfg { address: format!("127.0.0.1:{}", bg.local_addr.port()), tls: true, pin: bg.fingerprint.clone().unwrap() };
    let host = client::start(cfg.clone(), [23u8; 32], "Anfitrião".into());
    let viewer = client::start(cfg.clone(), [24u8; 32], "Visualizador".into());
    let Some(Event::Online { id: host_id }) = wait(&host.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("anfitrião offline") };
    let Some(Event::Online { id: viewer_id }) = wait(&viewer.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("visualizador offline") };
    viewer.tx.send(client::Command::Connect { target: host_id.clone() }).unwrap();
    let Some(Event::SessionReady { session: vs, secret: vsec, .. }) = wait(&viewer.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
    let Some(Event::Incoming { session: hs, secret: hsec, from_id, .. }) = wait(&host.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
    let (htx, _hrx) = channel();
    let opt = HostOptions { passwords: vec!["s3nha-gnome".into()], name: "Anfitrião".into(), downloads: dir.join("recebidos"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: false, id: host_id.clone(), tech_ca: None, support_code: String::new(), support_tech: String::new(), techs_direct: false, file_roots: Vec::new() };
    let _hh = session::host(cfg.clone(), hs, hsec, from_id, "Visualizador".into(), opt, htx);
    let remote = Arc::new(Mutex::new(Remote::default()));
    let (vtx, vrx) = channel();
    let vh = session::viewer(cfg, vs, vsec, "s3nha-gnome".into(), viewer_id, "Visualizador".into(), dir.join("baixados"), remote.clone(), vtx, host_id, None);
    // Conecta mesmo bloqueada: as telas vêm do GNOME, a imagem não.
    let monitors = match wait(&vrx, 20, |e| matches!(e, ViewerEvent::Connected { .. } | ViewerEvent::Ended(_))) {
        Some(ViewerEvent::Connected { monitors, .. }) => monitors,
        Some(ViewerEvent::Ended(r)) => panic!("encerrou: {r}"),
        _ => panic!("não conectou com a tela bloqueada"),
    };
    assert_eq!(monitors.len(), 2, "{monitors:?}");
    let locked = |what: &str| match wait(&vrx, 10, |e| matches!(e, ViewerEvent::Locked(_) | ViewerEvent::Unlocked | ViewerEvent::Ended(_))) {
        Some(ViewerEvent::Locked(e)) => e,
        Some(ViewerEvent::Ended(r)) => panic!("{what}: encerrou: {r}"),
        _ => panic!("{what}: não pediu a senha"),
    };
    assert_eq!(locked("ao conectar"), None);
    assert_eq!(remote.lock().unwrap().version, 0, "veio imagem com a tela bloqueada");
    // Senha errada: avisa e continua pedindo.
    vh.cmd.send(session::Cmd::Unlock("errada".into())).unwrap();
    assert_eq!(locked("senha errada").as_deref(), Some(elo_core::lock::WRONG));
    let unlock = || {
        vh.cmd.send(session::Cmd::Unlock("certa-123".into())).unwrap();
        assert!(wait(&vrx, 10, |e| matches!(e, ViewerEvent::Unlocked)).is_some(), "não desbloqueou");
    };
    let image_after = |v0: u64, what: &str| {
        let end = Instant::now() + Duration::from_secs(15);
        while remote.lock().unwrap().version <= v0 {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    unlock();
    image_after(0, "a imagem não chegou depois de desbloquear");
    // Bloqueia no meio do acesso: pede a senha de novo e a imagem volta.
    fake_logind("Lock");
    assert_eq!(locked("no meio do acesso"), None);
    let v0 = remote.lock().unwrap().version;
    unlock();
    image_after(v0, "a imagem não voltou depois de desbloquear de novo");
    assert!(!matches!(vrx.try_recv(), Ok(ViewerEvent::Ended(_))), "a sessão caiu");
    vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Um acesso com senha a `host` (já online), como o app faz.
#[cfg(unix)]
// (A imagem e as telas só são conferidas nos testes do GNOME, no Linux.)
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct GnomeAccess {
    vh: session::Handle,
    vrx: std::sync::mpsc::Receiver<ViewerEvent>,
    remote: Arc<Mutex<Remote>>,
    monitors: Vec<elo_proto::msg::Monitor>,
    _hh: session::Handle,
}

#[cfg(unix)]
fn gnome_access(cfg: &ServerCfg, host: &client::Control, host_id: &str, seed: u8, dir: &std::path::Path) -> GnomeAccess {
    let viewer = client::start(cfg.clone(), [seed; 32], format!("Visualizador {seed}"));
    let Some(Event::Online { id: viewer_id }) = wait(&viewer.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("visualizador offline") };
    viewer.tx.send(client::Command::Connect { target: host_id.into() }).unwrap();
    let Some(Event::SessionReady { session: vs, secret: vsec, .. }) = wait(&viewer.rx, 10, |e| matches!(e, Event::SessionReady { .. })) else { panic!("sem sessão") };
    let Some(Event::Incoming { session: hs, secret: hsec, from_id, .. }) = wait(&host.rx, 5, |e| matches!(e, Event::Incoming { .. })) else { panic!("convite não chegou") };
    let (htx, _hrx) = channel();
    let opt = HostOptions { passwords: vec!["s3nha-gnome".into()], name: "Anfitrião".into(), downloads: dir.join("recebidos"), default_permissions: Default::default(), restart: restart_simulado, terminal: terminal_simulado, audio: false, id: host_id.into(), tech_ca: None, support_code: String::new(), support_tech: String::new(), techs_direct: false, file_roots: Vec::new() };
    let _hh = session::host(cfg.clone(), hs, hsec, from_id, format!("Visualizador {seed}"), opt, htx);
    let remote = Arc::new(Mutex::new(Remote::default()));
    let (vtx, vrx) = channel();
    let vh = session::viewer(cfg.clone(), vs, vsec, "s3nha-gnome".into(), viewer_id, format!("Visualizador {seed}"), dir.join("baixados"), remote.clone(), vtx, host_id.into(), None);
    // (O cliente do visualizador pode acabar: a sessão já está combinada.)
    std::mem::forget(viewer);
    let monitors = match wait(&vrx, 20, |e| matches!(e, ViewerEvent::Connected { .. } | ViewerEvent::Ended(_))) {
        Some(ViewerEvent::Connected { monitors, .. }) => monitors,
        Some(ViewerEvent::Ended(r)) => panic!("encerrou: {r}"),
        _ => panic!("não conectou"),
    };
    GnomeAccess { vh, vrx, remote, monitors, _hh }
}

/// Servidor e anfitrião online.
#[cfg(unix)]
fn gnome_host(tag: &str, seed: u8) -> (elo_server::Background, ServerCfg, client::Control, String, std::path::PathBuf) {
    session::AUDIO_ON_START.store(false, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("elo-e2e-{tag}-{}", std::process::id()));
    let bg = elo_server::Background::start(elo_server::Config { listen: "127.0.0.1:0".into(), data: dir.clone(), tls: elo_server::Tls::SelfSigned, retention_days: 90, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::Off }).unwrap();
    let cfg = ServerCfg { address: format!("127.0.0.1:{}", bg.local_addr.port()), tls: true, pin: bg.fingerprint.clone().unwrap() };
    let host = client::start(cfg.clone(), [seed; 32], "Anfitrião".into());
    let Some(Event::Online { id: host_id }) = wait(&host.rx, 10, |e| matches!(e, Event::Online { .. })) else { panic!("anfitrião offline") };
    (bg, cfg, host, host_id, dir)
}

/// Dois acessos ao mesmo tempo no GNOME (ou uma reconexão, em que o acesso
/// velho ainda não caiu): quando um acaba, a imagem do outro continua
/// chegando (antes congelava, com o mouse ainda funcionando). Quando os dois
/// acabam, a sessão do GNOME fecha na hora (antes ficava 5 min aberta, com o
/// aviso de compartilhamento no alto da tela).
#[cfg(target_os = "linux")]
#[test]
fn gnome_two_accesses_share_the_screen() {
    if std::env::var("ELO_E2E_GNOME").is_err() {
        eprintln!("fora de um GNOME de teste: pulado");
        return;
    }
    let (_bg, cfg, host, host_id, dir) = gnome_host("duas", 25);
    let a = gnome_access(&cfg, &host, &host_id, 26, &dir);
    let b = gnome_access(&cfg, &host, &host_id, 27, &dir);
    let until = |r: &Arc<Mutex<Remote>>, what: &str, f: &dyn Fn(&Remote) -> bool| {
        let end = Instant::now() + Duration::from_secs(15);
        while !f(&r.lock().unwrap()) {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    until(&a.remote, "a imagem do primeiro não chegou", &|r| r.version > 0);
    until(&b.remote, "a imagem do segundo não chegou", &|r| r.version > 0);
    // O primeiro sai; o segundo mexe o mouse e a imagem dele acompanha.
    a.vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(2));
    let w = b.monitors[0].width as usize;
    let area = move |r: &Remote| -> Vec<u8> { (300..340).flat_map(|y| (500..540).map(move |x| (y * w + x) * 4)).map(|i| r.dec.rgba[i]).collect() };
    for (n, (x, y)) in [(510, 310), (530, 330), (515, 325)].into_iter().enumerate() {
        let before = area(&b.remote.lock().unwrap());
        b.vh.cmd.send(session::Cmd::Input(elo_proto::msg::Input::MouseMove { x, y })).unwrap();
        until(&b.remote, &format!("a imagem do segundo congelou quando o primeiro saiu (movimento {n})"), &|r| area(r) != before);
    }
    assert!(!matches!(b.vrx.try_recv(), Ok(ViewerEvent::Ended(_))), "a sessão do segundo caiu");
    // Os dois saíram: a sessão com o GNOME fecha logo.
    b.vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let end = Instant::now() + Duration::from_secs(5);
    while elo_core::wayland::session_open_for_test() {
        assert!(Instant::now() < end, "a sessão do GNOME ficou aberta depois do último acesso");
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Texto digitado de longe com acentos no GNOME: "ã", "õ", "ê" e "à" não
/// existem direto nos teclados `us+intl` e ABNT2 e o sistema descartava
/// ("não" chegava "no"). Só no GNOME de teste, com uma janela de texto que
/// grava o que recebe em `ELO_E2E_TEXTO`.
#[cfg(target_os = "linux")]
#[test]
fn gnome_types_accents() {
    let (Ok(_), Ok(out)) = (std::env::var("ELO_E2E_GNOME"), std::env::var("ELO_E2E_TEXTO")) else {
        eprintln!("fora de um GNOME de teste com ELO_E2E_TEXTO: pulado");
        return;
    };
    let (_bg, cfg, host, host_id, dir) = gnome_host("acentos", 28);
    let a = gnome_access(&cfg, &host, &host_id, 29, &dir);
    use elo_proto::msg::{Input, Key};
    // A visão geral do GNOME (aberta ao iniciar) pega o teclado: Esc fecha.
    for down in [true, false] {
        a.vh.cmd.send(session::Cmd::Input(Input::Key { key: Key::Escape, down })).unwrap();
    }
    std::thread::sleep(Duration::from_millis(800));
    let text = "não você à ç ü á Ã";
    // Como alguém digitando rápido (40 letras por segundo): cada tecla vem
    // numa mensagem.
    for c in text.chars() {
        a.vh.cmd.send(session::Cmd::Input(Input::Text(c.to_string()))).unwrap();
        std::thread::sleep(Duration::from_millis(25));
    }
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let got = std::fs::read_to_string(&out).unwrap_or_default();
        if got == text {
            break;
        }
        assert!(Instant::now() < end, "chegou {got:?}, esperado {text:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
    a.vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Monitor desligado no meio do acesso (um HDMI que some): o GNOME fecha a
/// sessão, o Elo abre outra e quem acessa recebe a lista nova de telas (antes
/// ficava com a do começo). Só no GNOME de teste, com `ELO_E2E_MONITORES`:
/// o comando que, com "um", deixa só o primeiro monitor ligado e, com "dois",
/// liga os dois de novo.
#[cfg(target_os = "linux")]
#[test]
fn gnome_monitor_unplugged() {
    let (Ok(_), Ok(cmd)) = (std::env::var("ELO_E2E_GNOME"), std::env::var("ELO_E2E_MONITORES")) else {
        eprintln!("fora de um GNOME de teste com ELO_E2E_MONITORES: pulado");
        return;
    };
    let (_bg, cfg, host, host_id, dir) = gnome_host("monitor", 30);
    let a = gnome_access(&cfg, &host, &host_id, 31, &dir);
    assert_eq!(a.monitors.len(), 2, "{:?}", a.monitors);
    let end = Instant::now() + Duration::from_secs(15);
    while a.remote.lock().unwrap().version == 0 {
        assert!(Instant::now() < end, "a imagem não chegou");
        std::thread::sleep(Duration::from_millis(50));
    }
    let monitors = |n: &str| assert!(Command::new("sh").args(["-c", &format!("{cmd} {n}")]).status().unwrap().success(), "não mudou os monitores ({n})");
    monitors("um");
    match wait(&a.vrx, 15, |e| matches!(e, ViewerEvent::Monitors(_) | ViewerEvent::Ended(_))) {
        Some(ViewerEvent::Monitors(list)) => assert_eq!(list.len(), 1, "{list:?}"),
        Some(ViewerEvent::Ended(r)) => panic!("encerrou: {r}"),
        _ => panic!("a lista de telas não mudou"),
    }
    // A imagem continua chegando da tela que ficou.
    let v0 = a.remote.lock().unwrap().version;
    a.vh.cmd.send(session::Cmd::Input(elo_proto::msg::Input::MouseMove { x: 200, y: 200 })).unwrap();
    let end = Instant::now() + Duration::from_secs(15);
    while a.remote.lock().unwrap().version <= v0 {
        assert!(Instant::now() < end, "a imagem não voltou depois de desligar o monitor");
        std::thread::sleep(Duration::from_millis(50));
    }
    // Liga de novo: a lista volta a ter as duas.
    monitors("dois");
    match wait(&a.vrx, 15, |e| matches!(e, ViewerEvent::Monitors(_) | ViewerEvent::Ended(_))) {
        Some(ViewerEvent::Monitors(list)) => assert_eq!(list.len(), 2, "{list:?}"),
        Some(ViewerEvent::Ended(r)) => panic!("encerrou: {r}"),
        _ => panic!("a lista de telas não voltou a ter as duas"),
    }
    a.vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Terminal de texto (como SSH): quem acessa abre o shell de lá, roda um
/// comando e a saída chega; `exit` fecha e avisa. Funciona sem a imagem.
#[cfg(unix)]
#[test]
fn text_terminal_like_ssh() {
    if !test_screen() {
        return;
    }
    let (_bg, cfg, host, host_id, dir) = gnome_host("terminal", 32);
    let a = gnome_access(&cfg, &host, &host_id, 33, &dir);
    a.vh.cmd.send(session::Cmd::ShellOpen { cols: 80, rows: 24 }).unwrap();
    // A conta só sai pronta se o shell rodou o comando (o eco do que foi digitado não tem "elo-42").
    a.vh.cmd.send(session::Cmd::ShellInput(b"echo elo-$((40+2))\r".to_vec())).unwrap();
    let mut out = Vec::new();
    let end = Instant::now() + Duration::from_secs(15);
    while !String::from_utf8_lossy(&out).contains("elo-42") {
        assert!(Instant::now() < end, "a saída do terminal não chegou: {:?}", String::from_utf8_lossy(&out));
        match a.vrx.recv_timeout(Duration::from_millis(100)) {
            Ok(ViewerEvent::ShellOutput(d)) => out.extend(d),
            Ok(ViewerEvent::ShellEnd(why)) => panic!("o terminal acabou: {why}"),
            _ => {}
        }
    }
    a.vh.cmd.send(session::Cmd::ShellInput(b"exit\r".to_vec())).unwrap();
    assert!(wait(&a.vrx, 10, |e| matches!(e, ViewerEvent::ShellEnd(_))).is_some(), "o exit não fechou o terminal");
    a.vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pedidos que o logind falso do GNOME de teste recebeu.
#[cfg(target_os = "linux")]
fn fake_logind_calls() -> String {
    let bus = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").expect("barramento de sistema do GNOME de teste");
    let o = Command::new("gdbus")
        .env("DBUS_SESSION_BUS_ADDRESS", bus)
        .args(["call", "--session", "--dest", "org.freedesktop.login1", "--object-path", "/org/freedesktop/login1/session/auto", "--method", "org.freedesktop.DBus.Properties.Get", "org.freedesktop.login1.Session", "Calls"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Socorro da tela travada no GNOME de teste (logind falso): o console de
/// texto (Ctrl+Alt+F3) troca para o terminal 3 e a volta ativa a sessão.
/// Reiniciar a sessão sem o login automático para o usuário é recusado com
/// o motivo, sem encerrar nada. (O reinício de emergência não entra em teste:
/// as teclas vão para o kernel desta máquina.)
#[cfg(target_os = "linux")]
#[test]
fn gnome_rescue_uses_logind() {
    if std::env::var("ELO_E2E_GNOME").is_err() {
        eprintln!("fora de um GNOME de teste: pulado");
        return;
    }
    use elo_proto::msg::Rescue;
    let (_bg, cfg, host, host_id, dir) = gnome_host("socorro", 34);
    let a = gnome_access(&cfg, &host, &host_id, 35, &dir);
    let until_call = |what: &str| {
        let end = Instant::now() + Duration::from_secs(10);
        while !fake_logind_calls().contains(what) {
            assert!(Instant::now() < end, "o logind não recebeu {what}: {}", fake_logind_calls());
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    a.vh.cmd.send(session::Cmd::Rescue(Rescue::TextConsole)).unwrap();
    until_call("SwitchTo 3");
    a.vh.cmd.send(session::Cmd::Rescue(Rescue::GraphicConsole)).unwrap();
    until_call("Activate");
    // O usuário do logind falso ("teste") não tem login automático aqui.
    a.vh.cmd.send(session::Cmd::Rescue(Rescue::RestartSession)).unwrap();
    match wait(&a.vrx, 10, |e| matches!(e, ViewerEvent::Notice(t) if t.contains("login automático")) || matches!(e, ViewerEvent::Ended(_))) {
        Some(ViewerEvent::Notice(_)) => {}
        Some(ViewerEvent::Ended(r)) => panic!("encerrou: {r}"),
        _ => panic!("não avisou que falta o login automático"),
    }
    assert!(!fake_logind_calls().contains("Terminate"), "encerrou a sessão sem login automático");
    a.vh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::fs::remove_dir_all(&dir);
}
