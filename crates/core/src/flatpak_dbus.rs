// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! D-Bus dentro do Flatpak: um repassador entre as bibliotecas do Elo e o sistema.
//!
//! No Flatpak, toda conexão passa pelo `xdg-dbus-proxy`. Até a versão 0.1.5 (Ubuntu 24.04,
//! por exemplo) ele derruba quem manda a autenticação e a primeira mensagem de uma vez, sem
//! esperar as respostas, e é assim que o `zbus` 6 conecta. Sem essa conexão não há portais:
//! tela no Wayland, início automático, fim da sessão.
//!
//! Como cada biblioteca abre a própria conexão pelo endereço que está no ambiente, o Elo
//! troca esse endereço pelo de um socket dele e repassa cada conexão: a autenticação linha
//! por linha, esperando cada resposta, e depois as mensagens inteiras, com os descritores de
//! arquivo que vierem junto (a tela do PipeWire chega por um deles).
//!
//! Trocar o ambiente do próprio processo pede código `unsafe`; no lugar disso, o Elo se
//! executa de novo (mesmo processo) já com o ambiente trocado.

use std::io::{self, IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::net::Shutdown;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags};

/// O barramento da sessão e o da acessibilidade (leitor de tela).
const ENDERECOS: [&str; 2] = ["DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS"];
/// PID do Elo que repassa. Num processo aberto por ele, não é o dele mesmo.
const DONO: &str = "ELO_DBUS_REPASSADOR";
/// Tamanho máximo de uma mensagem do D-Bus (da especificação).
const MAX_MENSAGEM: usize = 128 * 1024 * 1024;
/// Máximo de descritores por envio no Linux (SCM_MAX_FD).
const MAX_FDS: usize = 253;

fn guardado(var: &str) -> String {
    format!("ELO_ORIGINAL_{var}")
}

/// Chamar no começo do `main`, antes de qualquer thread ou conexão. Fora do Flatpak não faz
/// nada. Na primeira vez, executa o Elo de novo com o ambiente trocado (não volta); na
/// segunda, começa a repassar.
pub fn iniciar() {
    if !crate::flatpak::active() {
        return;
    }
    let var = |v: &str| std::env::var(v).ok().filter(|s| !s.is_empty());
    let eu = std::process::id().to_string();
    if var(DONO).as_deref() == Some(&eu) {
        for v in ENDERECOS {
            let (Some(aqui), Some(destino)) = (var(v).as_deref().and_then(caminho), var(&guardado(v)).as_deref().and_then(caminho)) else { continue };
            if let Err(e) = escutar(&aqui, destino) {
                eprintln!("[flatpak] sem o repassador do D-Bus ({v}): {e}");
            }
        }
        return;
    }
    let Some(pasta) = var("XDG_RUNTIME_DIR") else { return };
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1)).env(DONO, &eu);
    let mut algum = false;
    for (i, v) in ENDERECOS.into_iter().enumerate() {
        // Aberto por outro Elo: o endereço do ambiente é o dele; vale o original.
        let Some(original) = var(&guardado(v)).or_else(|| var(v)) else { continue };
        if caminho(&original).is_none() {
            continue;
        }
        cmd.env(guardado(v), &original).env(v, format!("unix:path={pasta}/elo-dbus-{eu}-{:08x}-{i}", rand::random::<u32>()));
        algum = true;
    }
    if algum {
        // Só volta se não deu certo: segue com o ambiente como estava.
        eprintln!("[flatpak] sem o repassador do D-Bus: {}", cmd.exec());
    }
}

/// O socket de um endereço `unix:path=…` do D-Bus (com `%xx` nos caracteres especiais).
fn caminho(endereco: &str) -> Option<PathBuf> {
    let opcoes = endereco.split(';').next()?.strip_prefix("unix:")?;
    let valor = opcoes.split(',').find_map(|o| o.strip_prefix("path="))?.as_bytes();
    let mut limpo = Vec::with_capacity(valor.len());
    let mut i = 0;
    while i < valor.len() {
        if valor[i] == b'%' {
            let hex = std::str::from_utf8(valor.get(i + 1..i + 3)?).ok()?;
            limpo.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            limpo.push(valor[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(limpo).ok()?))
}

/// Abre o socket (ao voltar, já dá para conectar) e repassa cada conexão para `destino`.
fn escutar(aqui: &Path, destino: PathBuf) -> io::Result<()> {
    let socket = UnixListener::bind(aqui)?;
    std::thread::Builder::new().name("elo-dbus".into()).spawn(move || {
        for app in socket.incoming() {
            let Ok(app) = app else {
                // Sem descritores livres, por exemplo: não gira em falso.
                std::thread::sleep(std::time::Duration::from_millis(100));
                continue;
            };
            let destino = destino.clone();
            let _ = std::thread::Builder::new().name("elo-dbus-ida".into()).spawn(move || {
                if let Err(e) = repassar(app, &destino) {
                    eprintln!("[flatpak] conexão com o D-Bus: {e}");
                }
            });
        }
    })?;
    Ok(())
}

fn repassar(app: UnixStream, destino: &Path) -> io::Result<()> {
    let bus = UnixStream::connect(destino)?;
    autenticar(&app, &bus)?;
    let (app2, bus2) = (app.try_clone()?, bus.try_clone()?);
    std::thread::Builder::new().name("elo-dbus-volta".into()).spawn(move || mensagens(&bus2, &app2))?;
    mensagens(&app, &bus);
    Ok(())
}

/// Autenticação: manda uma linha e espera a resposta antes da próxima, mesmo que o app já
/// tenha mandado todas. `BEGIN` não tem resposta: depois dele vêm as mensagens.
fn autenticar(app: &UnixStream, bus: &UnixStream) -> io::Result<()> {
    loop {
        let linha = ler_linha(app)?;
        (&mut &*bus).write_all(&linha)?;
        if linha == b"BEGIN\r\n" {
            return Ok(());
        }
        (&mut &*app).write_all(&ler_linha(bus)?)?;
    }
}

/// Byte a byte: o que vem depois da linha fica no socket (são poucas linhas, curtas).
fn ler_linha(mut s: &UnixStream) -> io::Result<Vec<u8>> {
    let mut linha = Vec::new();
    while !linha.ends_with(b"\r\n") {
        let mut b = [0u8];
        s.read_exact(&mut b)?;
        linha.push(b[0]);
        if linha.len() > 16 * 1024 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "linha de autenticação longa demais"));
        }
    }
    Ok(linha)
}

/// Repassa mensagens até um dos lados fechar, e então fecha os dois.
fn mensagens(de: &UnixStream, para: &UnixStream) {
    while let Ok(Some((dados, fds))) = ler_mensagem(de) {
        if enviar(para, &dados, &fds).is_err() {
            break;
        }
    }
    let _ = de.shutdown(Shutdown::Both);
    let _ = para.shutdown(Shutdown::Both);
}

/// Uma mensagem inteira, com os descritores dela: quem recebe conta com eles na mensagem
/// certa, então não dá para repassar pedaços soltos. `None`: o outro lado fechou.
fn ler_mensagem(s: &UnixStream) -> io::Result<Option<(Vec<u8>, Vec<OwnedFd>)>> {
    let mut fds = Vec::new();
    let mut dados = vec![0u8; 16];
    if !ler(s, &mut dados, &mut fds)? {
        return Ok(None);
    }
    dados.resize(tamanho(&dados)?, 0);
    if !ler(s, &mut dados[16..], &mut fds)? {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Some((dados, fds)))
}

/// Tamanho total da mensagem, pelos 16 primeiros bytes.
fn tamanho(inicio: &[u8]) -> io::Result<usize> {
    let invalida = || io::Error::new(io::ErrorKind::InvalidData, "mensagem do D-Bus inválida");
    let numero = |i: usize| {
        let b = [inicio[i], inicio[i + 1], inicio[i + 2], inicio[i + 3]];
        match inicio[0] {
            b'l' => Ok(u32::from_le_bytes(b) as u64),
            b'B' => Ok(u32::from_be_bytes(b) as u64),
            _ => Err(invalida()),
        }
    };
    let (corpo, campos) = (numero(4)?, numero(12)?);
    let total = 16 + campos.next_multiple_of(8) + corpo;
    if total > MAX_MENSAGEM as u64 {
        return Err(invalida());
    }
    Ok(total as usize)
}

/// Enche `buf`, juntando os descritores. `false`: fechou antes do primeiro byte.
fn ler(s: &UnixStream, buf: &mut [u8], fds: &mut Vec<OwnedFd>) -> io::Result<bool> {
    let mut lido = 0;
    while lido < buf.len() {
        let mut espaco = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_FDS))];
        let mut extras = RecvAncillaryBuffer::new(&mut espaco);
        let r = rustix::io::retry_on_intr(|| rustix::net::recvmsg(s.as_fd(), &mut [IoSliceMut::new(&mut buf[lido..])], &mut extras, RecvFlags::CMSG_CLOEXEC))?;
        for m in extras.drain() {
            if let RecvAncillaryMessage::ScmRights(vindos) = m {
                fds.extend(vindos);
            }
        }
        if r.flags.contains(ReturnFlags::CTRUNC) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "descritores perdidos"));
        }
        if r.bytes == 0 {
            return if lido == 0 { Ok(false) } else { Err(io::ErrorKind::UnexpectedEof.into()) };
        }
        lido += r.bytes;
    }
    Ok(true)
}

/// Manda tudo; os descritores vão com o primeiro pedaço.
fn enviar(s: &UnixStream, dados: &[u8], fds: &[OwnedFd]) -> io::Result<()> {
    let emprestados: Vec<_> = fds.iter().map(|f| f.as_fd()).collect();
    let mut enviado = 0;
    while enviado < dados.len() {
        let mut espaco = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(MAX_FDS))];
        let mut extras = SendAncillaryBuffer::new(&mut espaco);
        if enviado == 0 && !emprestados.is_empty() && !extras.push(SendAncillaryMessage::ScmRights(&emprestados)) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "descritores demais"));
        }
        enviado += rustix::io::retry_on_intr(|| rustix::net::sendmsg(s.as_fd(), &[IoSlice::new(&dados[enviado..])], &mut extras, SendFlags::NOSIGNAL))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Mensagem com `campos` e `corpo` bytes, no formato que `tamanho` entende.
    fn mensagem(campos: u32, corpo: u32, recheio: u8) -> Vec<u8> {
        let mut m = vec![b'l', 1, 0, 1];
        m.extend(corpo.to_le_bytes());
        m.extend(1u32.to_le_bytes());
        m.extend(campos.to_le_bytes());
        m.resize(16 + campos.next_multiple_of(8) as usize + corpo as usize, recheio);
        m
    }

    #[test]
    fn endereco_do_dbus() {
        assert_eq!(caminho("unix:path=/run/flatpak/bus"), Some("/run/flatpak/bus".into()));
        assert_eq!(caminho("unix:path=/run/a%20b,guid=00ff;tcp:host=x"), Some("/run/a b".into()));
        assert_eq!(caminho("unix:abstract=/tmp/x"), None);
        assert_eq!(caminho("tcp:host=localhost"), None);
        assert_eq!(caminho("unix:path=/run/%2"), None);
    }

    #[test]
    fn tamanho_da_mensagem() {
        assert_eq!(tamanho(&mensagem(0, 0, 0)).unwrap(), 16);
        assert_eq!(tamanho(&mensagem(13, 5, 0)).unwrap(), 16 + 16 + 5);
        let mut grande = mensagem(0, 0, 0);
        grande[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(tamanho(&grande).is_err());
        grande[0] = b'x';
        assert!(tamanho(&grande).is_err());
    }

    /// O app manda tudo de uma vez (como o zbus); o outro lado só pode receber cada linha
    /// depois de responder a anterior, e o descritor tem de chegar na mensagem dele.
    #[test]
    fn repassa_passo_a_passo_e_com_descritores() {
        let pasta = std::env::temp_dir().join(format!("elo-dbus-teste-{}", std::process::id()));
        std::fs::create_dir_all(&pasta).unwrap();
        let (aqui, destino) = (pasta.join("aqui"), pasta.join("destino"));
        let bus = UnixListener::bind(&destino).unwrap();
        escutar(&aqui, destino).unwrap();

        let (m1, m2) = (mensagem(13, 300_000, 1), mensagem(0, 40, 2));
        let (e1, e2) = (m1.clone(), m2.clone());
        let servidor = std::thread::spawn(move || {
            let (s, _) = bus.accept().unwrap();
            for (linha, resposta) in [(&b"\0AUTH EXTERNAL 31\r\n"[..], &b"OK 00ff\r\n"[..]), (b"NEGOTIATE_UNIX_FD\r\n", b"AGREE_UNIX_FD\r\n")] {
                assert_eq!(ler_linha(&s).unwrap(), linha);
                s.set_read_timeout(Some(Duration::from_millis(150))).unwrap();
                assert!((&s).read(&mut [0u8]).is_err(), "mandou antes da resposta");
                s.set_read_timeout(None).unwrap();
                (&s).write_all(resposta).unwrap();
            }
            assert_eq!(ler_linha(&s).unwrap(), b"BEGIN\r\n");
            let (d, f) = ler_mensagem(&s).unwrap().unwrap();
            assert!(d == e1 && f.is_empty());
            let (d, f) = ler_mensagem(&s).unwrap().unwrap();
            assert!(d == e2 && f.len() == 1);
            // Devolve o mesmo descritor e fecha.
            enviar(&s, &d, &f).unwrap();
        });

        let app = UnixStream::connect(&aqui).unwrap();
        let (dentro, mut fora) = UnixStream::pair().unwrap();
        let mut tudo = b"\0AUTH EXTERNAL 31\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\n".to_vec();
        tudo.extend(&m1);
        (&app).write_all(&tudo).unwrap();
        enviar(&app, &m2, &[dentro.into()]).unwrap();
        assert_eq!(ler_linha(&app).unwrap(), b"OK 00ff\r\n");
        assert_eq!(ler_linha(&app).unwrap(), b"AGREE_UNIX_FD\r\n");
        let (d, f) = ler_mensagem(&app).unwrap().unwrap();
        assert!(d == m2 && f.len() == 1);
        // É mesmo o descritor que saiu daqui.
        let volta = UnixStream::from(f.into_iter().next().unwrap());
        (&volta).write_all(b"oi").unwrap();
        let mut b = [0u8; 2];
        fora.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"oi");
        // O outro lado fechou: aqui também fecha.
        assert!(ler_mensagem(&app).unwrap().is_none());
        servidor.join().unwrap();
        let _ = std::fs::remove_dir_all(&pasta);
    }
}
