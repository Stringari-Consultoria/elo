// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Servidor do Elo (linha de comando). A lógica fica em `lib.rs`; o app
//! desktop embute o mesmo servidor.
//!
//! Uso: `elo-server --listen 0.0.0.0:21116 --data /var/lib/elo [--cert c.pem --key k.pem | --self-signed | --no-tls] [--proxy-confiavel IP] [--atualizacao avisar|systemd|reiniciar|desligada]`
//!      `elo-server --impressao --data /var/lib/elo` (mostra a impressão digital e sai)
//!      `elo-server --atualizar --data /var/lib/elo` (instala a versão nova; como root, pelo timer do systemd)

use std::path::PathBuf;

use elo_server::{Config, Server, Tls, UpdateMode};

fn args() -> (Config, bool) {
    let mut listen = format!("0.0.0.0:{}", elo_proto::DEFAULT_PORT);
    let mut data = PathBuf::from("elo-dados");
    let (mut cert, mut key, mut no_tls) = (None, None, false);
    let mut retention_days = 90;
    let mut show_fp = false;
    let mut show_setup = false;
    let mut trusted_proxies = Vec::new();
    let mut update = UpdateMode::Notify;
    let mut install = false;
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--listen" => listen = it.next().unwrap_or(listen),
            "--data" => data = it.next().map(PathBuf::from).unwrap_or(data),
            "--cert" => cert = it.next().map(PathBuf::from),
            "--key" => key = it.next().map(PathBuf::from),
            "--no-tls" => no_tls = true,
            "--retencao-dias" => retention_days = it.next().and_then(|d| d.parse().ok()).unwrap_or(retention_days),
            "--self-signed" => {}
            "--proxy-confiavel" => trusted_proxies.extend(it.next()),
            "--impressao" => show_fp = true,
            "--primeiro-acesso" => show_setup = true,
            "--atualizacao" => match it.next().as_deref().and_then(UpdateMode::parse) {
                Some(m) => update = m,
                None => {
                    eprintln!("--atualizacao: use avisar, systemd, reiniciar ou desligada");
                    std::process::exit(2);
                }
            },
            "--atualizar" => install = true,
            "-V" | "--version" => {
                println!("elo-server {}", elo_proto::build::describe(env!("CARGO_PKG_VERSION")));
                println!("código-fonte: {}", elo_proto::build::source_url());
                println!("{}", elo_proto::build::NOTICE);
                std::process::exit(0);
            }
            "-h" | "--help" => {
                println!("elo-server {}", env!("CARGO_PKG_VERSION"));
                println!("  elo-server --listen 0.0.0.0:21116 --data DIR [--cert C.pem --key K.pem | --self-signed | --no-tls] [--retencao-dias 90]");
                println!("  elo-server --impressao --data DIR    mostra a impressão digital do certificado autoassinado");
                println!("  elo-server --primeiro-acesso --data DIR  mostra o código para criar o primeiro administrador");
                println!("  --proxy-confiavel IP|REDE            proxy (ex.: cloudflared no Docker) que pode falar sem TLS e informar o IP real; repita para vários");
                println!("  --atualizacao MODO                   avisar (padrão: só mostra no painel), systemd (o timer elo-server-atualizar instala),");
                println!("                                       reiniciar (contêiner: sai sem sessões para subir a imagem nova) ou desligada");
                println!("  elo-server --atualizar --data DIR    baixa, confere a assinatura e instala a versão nova (root; usado pelo timer)");
                println!("Painel no navegador: https://<servidor>:21116/painel (administradores da organização)");
                std::process::exit(0);
            }
            other => eprintln!("opção desconhecida: {other}"),
        }
    }
    if show_fp {
        match elo_server::self_signed_fingerprint(&data) {
            Some(fp) => {
                println!("{fp}");
                std::process::exit(0);
            }
            None => {
                eprintln!("ainda não há certificado autoassinado em {}: inicie o servidor uma vez com --self-signed", data.display());
                std::process::exit(1);
            }
        }
    }
    if show_setup {
        // Para contêineres sem shell (a imagem não tem `cat`).
        match std::fs::read_to_string(data.join("primeiro-acesso.txt")) {
            Ok(t) => {
                print!("{t}");
                std::process::exit(0);
            }
            Err(_) => {
                eprintln!("sem código de primeiro acesso em {}: o servidor já tem administrador (ou ainda não subiu)", data.display());
                std::process::exit(1);
            }
        }
    }
    let tls = match (no_tls, cert, key) {
        (true, ..) => Tls::Off,
        (false, Some(cert), Some(key)) => Tls::Files { cert, key },
        _ => Tls::SelfSigned,
    };
    (Config { listen, data, tls, retention_days, trusted_proxies, update }, install)
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let (cfg, install) = args();
    if install {
        let port = cfg.listen.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(elo_proto::DEFAULT_PORT);
        let args = elo_server::atualizacao::InstallArgs { data: cfg.data, port };
        // Download e instalação são bloqueantes: fora do tokio.
        let code = tokio::task::spawn_blocking(move || elo_server::atualizacao::install(&args)).await.unwrap_or(1);
        std::process::exit(code);
    }
    let listen = cfg.listen.clone();
    let server = Server::bind(cfg).await?;
    if let Some(fp) = &server.fingerprint {
        eprintln!("Certificado autoassinado. Impressão digital (SHA-256) para os apps: {fp}");
    }
    eprintln!("Elo servidor em {listen} ({})", if server.tls() { "TLS" } else { "sem TLS: só aceita o próprio computador e os proxies confiáveis" });
    // AGPL, seção 13: quem usa este servidor pela rede tem direito ao código
    // dele (os apps também recebem este endereço ao conectar).
    eprintln!("elo-server {} · código-fonte: {}", elo_proto::build::describe(env!("CARGO_PKG_VERSION")), elo_proto::build::source_url());
    eprintln!("Painel no navegador: /painel na mesma porta (entre com um administrador da organização)");
    server.run().await
}
