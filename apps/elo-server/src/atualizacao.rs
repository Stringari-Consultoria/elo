// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Atualização do servidor avulso.
//!
//! O mesmo manifesto assinado do app (`latest.json` + `latest.json.sig`,
//! Ed25519) traz os pacotes do servidor. Quem roda o servidor escolhe o modo
//! ([`UpdateMode`]):
//!
//! - serviço do systemd (.deb ou `instalar.sh`): o timer
//!   `elo-server-atualizar` roda `elo-server --atualizar` como root de
//!   madrugada, espera não haver sessões e instala; o painel pode pedir agora;
//! - contêiner (Kubernetes): o servidor sai quando não há sessões, e o
//!   orquestrador sobe a imagem nova (`imagePullPolicy: Always`);
//! - avisar: só mostra no painel que há versão nova (Docker comum);
//! - embutido no app: o app Elo se atualiza e traz o servidor junto.
//!
//! Nada é instalado sem a assinatura do manifesto e o SHA-256 do pacote.
//! Para testes, `ELO_UPDATE_URL` troca o endereço do manifesto.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Chave pública que assina os manifestos (a mesma do app; a privada fica só no GitHub).
const PUBLIC_KEY_HEX: &str = "c3c399f071fbfd079b48b50a7464bacd5b0f47f46d8c41b7b3081f5614fc1386";

const MANIFEST_URL: &str = "https://github.com/Stringari-Consultoria/elo/releases/latest/download/latest.json";

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Arquivo que o painel cria para pedir a atualização agora (o serviço
/// `elo-server-atualizar.path` vigia).
pub const REQUEST_FILE: &str = "atualizar-agora";
/// Resultado da última instalação (gravado pelo `--atualizar`, lido pelo painel).
pub const RESULT_FILE: &str = "atualizacao.json";
/// Versão para a qual o contêiner já reiniciou (não reinicia em laço se a
/// imagem nova ainda não chegou ao registro).
pub const RESTART_FILE: &str = "atualizacao-reinicio";

/// Como este servidor se atualiza.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateMode {
    /// Não verifica (testes).
    #[default]
    Off,
    /// Embutido no app: o app Elo se atualiza e traz o servidor junto.
    App,
    /// Só avisa no painel que há versão nova.
    Notify,
    /// Serviço do systemd: o timer `elo-server-atualizar` instala.
    Systemd,
    /// Contêiner: sai quando não há sessões, para o orquestrador baixar a imagem nova.
    Restart,
}

impl UpdateMode {
    pub fn parse(s: &str) -> Option<UpdateMode> {
        Some(match s {
            "desligada" | "nao" | "não" => UpdateMode::Off,
            "avisar" => UpdateMode::Notify,
            "systemd" => UpdateMode::Systemd,
            "reiniciar" => UpdateMode::Restart,
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            UpdateMode::Off => "desligada",
            UpdateMode::App => "app",
            UpdateMode::Notify => "avisar",
            UpdateMode::Systemd => "systemd",
            UpdateMode::Restart => "reiniciar",
        }
    }

    /// Verifica o manifesto de tempos em tempos.
    pub fn checks(self) -> bool {
        matches!(self, UpdateMode::Notify | UpdateMode::Systemd | UpdateMode::Restart)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub version: String,
    /// Endereço da pasta da release (termina em `/`).
    pub base_url: String,
    pub assets: HashMap<String, Asset>,
}

/// O que o painel mostra sobre as atualizações.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    /// Última verificação (segundos desde 1970; 0 = ainda não verificou).
    pub verificado: u64,
    /// Versão mais nova publicada, se for mais nova que esta.
    pub disponivel: Option<String>,
    pub erro: Option<String>,
}

/// Resultado do `--atualizar` (arquivo [`RESULT_FILE`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Outcome {
    pub quando: u64,
    pub de: String,
    pub para: String,
    /// "instalada", "em dia" ou a mensagem de erro.
    pub resultado: String,
}

/// Versão `a` é mais nova que `b` (números separados por ponto).
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| s.trim_start_matches('v').split(['.', '-']).take(3).map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(a) > parse(b)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent(format!("elo-server/{CURRENT}"))
        .build()
        .into()
}

fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut r = agent().get(url).call().map_err(|e| format!("{url}: {e}"))?;
    r.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| format!("{url}: {e}"))
}

fn hex(s: &str) -> Option<Vec<u8>> {
    (0..s.len()).step_by(2).map(|i| s.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect()
}

/// Confere a assinatura Ed25519 do manifesto.
pub fn verify(msg: &[u8], sig: &[u8], key: &[u8]) -> Result<(), String> {
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(msg, sig).map_err(|_| "assinatura do manifesto não confere: atualização recusada".to_string())
}

/// Baixa e valida o manifesto (`ELO_UPDATE_URL` troca o endereço, para testes).
pub fn fetch_manifest() -> Result<Manifest, String> {
    let url = std::env::var("ELO_UPDATE_URL").unwrap_or_else(|_| MANIFEST_URL.to_string());
    let key = hex(PUBLIC_KEY_HEX).ok_or("chave de atualização inválida")?;
    let body = get(&url, 256 * 1024)?;
    let sig = get(&format!("{url}.sig"), 1024)?;
    verify(&body, &sig, &key)?;
    serde_json::from_slice(&body).map_err(|e| format!("manifesto inválido: {e}"))
}

/// Verifica se há versão nova (bloqueia: chame fora do tokio).
pub fn check() -> Status {
    let mut s = Status { verificado: crate::now_secs(), ..Default::default() };
    match fetch_manifest() {
        Ok(m) if newer(&m.version, CURRENT) => s.disponivel = Some(m.version),
        Ok(_) => {}
        Err(e) => s.erro = Some(e),
    }
    s
}

/// Chaves do pacote deste computador no manifesto: (.deb, .tar.gz).
fn asset_keys() -> (String, String) {
    let deb = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        a => a,
    };
    (format!("servidor-deb-{deb}"), format!("servidor-linux-{}", std::env::consts::ARCH))
}

pub fn read_outcome(data: &Path) -> Option<Outcome> {
    serde_json::from_slice(&std::fs::read(data.join(RESULT_FILE)).ok()?).ok()
}

fn write_outcome(data: &Path, o: &Outcome) {
    if let Ok(j) = serde_json::to_vec_pretty(o) {
        let p = data.join(RESULT_FILE);
        if std::fs::write(&p, j).is_ok() {
            // O serviço do servidor roda com outro usuário (DynamicUser) e precisa ler.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644));
            }
        }
    }
}

/// Pasta temporária só nossa, apagada ao sair.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<TempDir, String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("elo-server-atualizacao-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700));
        }
        Ok(TempDir(p))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Baixa o pacote e confere tamanho e SHA-256 do manifesto.
fn download(m: &Manifest, a: &Asset, dir: &Path) -> Result<PathBuf, String> {
    // O nome vem do manifesto assinado, mas não vira caminho fora da pasta.
    if a.name.contains('/') || a.name.contains("..") {
        return Err(format!("nome de pacote inválido: {}", a.name));
    }
    let data = get(&format!("{}{}", m.base_url, a.name), a.size + 1024)?;
    if data.len() as u64 != a.size {
        return Err(format!("{}: tamanho diferente do manifesto", a.name));
    }
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if sum != a.sha256.to_lowercase() {
        return Err(format!("{}: SHA-256 não confere: atualização recusada", a.name));
    }
    let p = dir.join(&a.name);
    std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(p)
}

fn run(cmd: &mut std::process::Command) -> Result<(), String> {
    let out = cmd.output().map_err(|e| format!("{cmd:?}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("{cmd:?}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Sessões em andamento no servidor que roda nesta máquina (`None` se não respondeu).
fn active_sessions(port: u16) -> Option<u64> {
    let mut r = agent().get(&format!("http://127.0.0.1:{port}/saude")).call().ok()?;
    let v: serde_json::Value = serde_json::from_slice(&r.body_mut().with_config().limit(64 * 1024).read_to_vec().ok()?).ok()?;
    v["sessoes_ativas"].as_u64()
}

/// Opções do `elo-server --atualizar`.
pub struct InstallArgs {
    pub data: PathBuf,
    pub port: u16,
}

/// `elo-server --atualizar`: instala a versão nova (roda como root pelo
/// `elo-server-atualizar.service`). Devolve o código de saída.
pub fn install(args: &InstallArgs) -> i32 {
    if !cfg!(target_os = "linux") {
        eprintln!("a atualização automática do servidor avulso é só no Linux: baixe o pacote novo em {}/releases/latest", elo_proto::build::REPO);
        return 1;
    }
    // Pedido do painel: instala já, sem esperar as sessões acabarem.
    let request = args.data.join(REQUEST_FILE);
    let now = request.exists();
    let _ = std::fs::remove_file(&request);
    let m = match fetch_manifest() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("atualização: {e}");
            write_outcome(&args.data, &Outcome { quando: crate::now_secs(), de: CURRENT.into(), para: String::new(), resultado: e });
            return 1;
        }
    };
    if !newer(&m.version, CURRENT) {
        println!("elo-server {CURRENT} já é a versão mais nova");
        write_outcome(&args.data, &Outcome { quando: crate::now_secs(), de: CURRENT.into(), para: m.version, resultado: "em dia".into() });
        return 0;
    }
    if !now {
        // Até 3 horas esperando ninguém estar em sessão; depois instala assim mesmo.
        for _ in 0..36 {
            match active_sessions(args.port) {
                Some(n) if n > 0 => {
                    println!("{n} sessão(ões) em andamento: esperando para atualizar");
                    std::thread::sleep(Duration::from_secs(300));
                }
                _ => break,
            }
        }
    }
    let result = install_version(&m);
    let resultado = match &result {
        Ok(()) => "instalada".to_string(),
        Err(e) => e.clone(),
    };
    write_outcome(&args.data, &Outcome { quando: crate::now_secs(), de: CURRENT.into(), para: m.version.clone(), resultado });
    match result {
        Ok(()) => {
            println!("elo-server atualizado de {CURRENT} para {}", m.version);
            0
        }
        Err(e) => {
            eprintln!("atualização para {}: {e}", m.version);
            1
        }
    }
}

fn install_version(m: &Manifest) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let (deb_key, tar_key) = asset_keys();
    let from_deb = exe == Path::new("/usr/bin/elo-server") && Path::new("/var/lib/dpkg/info/elo-server.list").exists();
    if from_deb {
        let a = m.assets.get(&deb_key).ok_or(format!("a versão {} não tem o pacote {deb_key}", m.version))?;
        let tmp = TempDir::new()?;
        let p = download(m, a, &tmp.0)?;
        // O postinst do pacote reinicia o serviço.
        return run(std::process::Command::new("dpkg").args(["--force-confold", "-i"]).arg(&p).env("DEBIAN_FRONTEND", "noninteractive"));
    }
    replace_from_tarball(m, &tar_key, &exe)?;
    if Path::new("/run/systemd/system").exists() {
        run(std::process::Command::new("systemctl").args(["try-restart", "elo-server.service"]))?;
    }
    Ok(())
}

/// Baixa o .tar.gz, confere o executável novo e troca `exe` por ele.
fn replace_from_tarball(m: &Manifest, key: &str, exe: &Path) -> Result<(), String> {
    let a = m.assets.get(key).ok_or(format!("a versão {} não tem o pacote {key}", m.version))?;
    let tmp = TempDir::new()?;
    let p = download(m, a, &tmp.0)?;
    let out = tmp.0.join("x");
    std::fs::create_dir(&out).map_err(|e| e.to_string())?;
    run(std::process::Command::new("tar").arg("-xzf").arg(&p).arg("-C").arg(&out).arg("--no-same-owner"))?;
    let new = std::fs::read_dir(&out).map_err(|e| e.to_string())?.flatten().map(|d| d.path().join("elo-server")).find(|p| p.is_file()).ok_or("o pacote não tem o elo-server")?;
    // Confere que o executável novo roda e é da versão anunciada.
    let v = std::process::Command::new(&new).arg("--version").output().map_err(|e| format!("executável novo: {e}"))?;
    let v = String::from_utf8_lossy(&v.stdout);
    let mut words = v.split_whitespace();
    if words.next() != Some("elo-server") || words.next() != Some(m.version.as_str()) {
        return Err(format!("o executável novo diz {:?}, esperava {}", v.lines().next().unwrap_or(""), m.version));
    }
    // Troca atômica na mesma pasta: quem estiver rodando segue com o antigo até reiniciar.
    let dir = exe.parent().ok_or("pasta do elo-server desconhecida")?;
    let staged = dir.join(".elo-server.novo");
    std::fs::copy(&new, &staged).map_err(|e| format!("{}: {e}", staged.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&staged, exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    Ok(())
}

/// O timer do systemd está ligado (o servidor roda sem root e só olha os links).
pub fn timer_enabled() -> bool {
    ["/etc/systemd/system/timers.target.wants/elo-server-atualizar.timer", "/etc/systemd/system/multi-user.target.wants/elo-server-atualizar.timer"].iter().any(|p| Path::new(p).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_modes() {
        assert!(newer("0.2.16", "0.2.15"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(!newer("0.2.15", "0.2.15"));
        assert!(!newer("0.2.9", "0.2.15"));
        for m in [UpdateMode::Off, UpdateMode::Notify, UpdateMode::Systemd, UpdateMode::Restart] {
            assert_eq!(UpdateMode::parse(m.key()), Some(m));
        }
        assert_eq!(UpdateMode::parse("sempre"), None);
    }

    #[test]
    fn signature_is_checked() {
        use ring::signature::KeyPair;
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let msg = br#"{"version":"9.9.9"}"#;
        let sig = kp.sign(msg);
        assert!(verify(msg, sig.as_ref(), kp.public_key().as_ref()).is_ok());
        assert!(verify(b"outro", sig.as_ref(), kp.public_key().as_ref()).is_err());
        assert!(verify(msg, sig.as_ref(), &hex(PUBLIC_KEY_HEX).unwrap()).is_err());
        assert_eq!(hex(PUBLIC_KEY_HEX).unwrap().len(), 32);
    }

    /// Troca pelo .tar.gz: só com o SHA-256 certo e um executável da versão anunciada.
    #[cfg(unix)]
    #[test]
    fn tarball_replaces_the_executable() {
        use std::io::{BufRead, Write};
        let dir = TempDir::new().unwrap();
        let pkg = dir.0.join("pacote/elo-server-9.9.9-linux-x86_64");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("elo-server"), "#!/bin/sh\necho 'elo-server 9.9.9 (teste)'\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(pkg.join("elo-server"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let tgz = dir.0.join("elo-server-9.9.9-linux-x86_64.tar.gz");
        run(std::process::Command::new("tar").arg("-czf").arg(&tgz).arg("-C").arg(dir.0.join("pacote")).arg("elo-server-9.9.9-linux-x86_64")).unwrap();
        let body = std::fs::read(&tgz).unwrap();
        let sum: String = Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let mut r = std::io::BufReader::new(s);
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) <= 2 {
                        break;
                    }
                }
                let mut s = r.into_inner();
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        let asset = |sha: &str| Asset { name: "elo-server-9.9.9-linux-x86_64.tar.gz".into(), sha256: sha.into(), size: std::fs::metadata(&tgz).unwrap().len() };
        let manifest = |sha: &str, version: &str| Manifest { version: version.into(), base_url: base.clone(), assets: HashMap::from([("servidor".to_string(), asset(sha))]) };
        let exe = dir.0.join("bin/elo-server");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "antigo").unwrap();
        // SHA-256 errado: nada muda.
        let e = replace_from_tarball(&manifest(&"0".repeat(64), "9.9.9"), "servidor", &exe).unwrap_err();
        assert!(e.contains("SHA-256"), "{e}");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "antigo");
        // Executável de outra versão: recusado.
        let e = replace_from_tarball(&manifest(&sum, "9.9.10"), "servidor", &exe).unwrap_err();
        assert!(e.contains("esperava 9.9.10"), "{e}");
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "antigo");
        // Tudo certo: trocado, executável, sem sobras na pasta.
        replace_from_tarball(&manifest(&sum, "9.9.9"), "servidor", &exe).unwrap();
        assert!(std::fs::read_to_string(&exe).unwrap().contains("elo-server 9.9.9"));
        let names: Vec<_> = std::fs::read_dir(exe.parent().unwrap()).unwrap().flatten().map(|d| d.file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("elo-server")]);
    }

    /// Manifesto de teste assinado pelo CI com a chave real (`openssl pkeyutl`).
    #[test]
    fn real_key_matches_the_app() {
        let body = include_bytes!("../../elo/src/testdata/latest.json");
        let sig = include_bytes!("../../elo/src/testdata/latest.json.sig");
        let key = hex(PUBLIC_KEY_HEX).unwrap();
        verify(body, sig, &key).unwrap();
        let mut bad = body.to_vec();
        bad[20] ^= 1;
        assert!(verify(&bad, sig, &key).is_err());
    }
}
