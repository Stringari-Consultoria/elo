// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Núcleo do Elo: conexão com o servidor, sessões e acesso ao sistema.

#![forbid(unsafe_code)]

#[cfg(not(target_os = "android"))]
pub mod audio;
#[cfg(target_os = "android")]
#[path = "audio_none.rs"]
pub mod audio;
#[cfg(target_os = "linux")]
mod awake;
pub mod client;
/// Captura e controle vindos de quem embute o Elo (usado no Android).
pub mod embedded;
/// Fechar sozinho ao desligar, reiniciar ou sair da conta.
#[cfg(target_os = "linux")]
pub mod fim;
/// Elo instalado como Flatpak: portais no lugar de mexer no sistema.
#[cfg(target_os = "linux")]
pub mod flatpak;
#[cfg(target_os = "linux")]
pub mod flatpak_dbus;
#[cfg(target_os = "linux")]
mod keymap;
#[cfg(target_os = "linux")]
pub mod lock;
pub mod net;
pub mod platform;
pub mod session;
pub mod shell;
#[cfg(target_os = "linux")]
mod mutter;
#[cfg(target_os = "linux")]
pub mod rescue;
#[cfg(target_os = "linux")]
pub mod uinput;
#[cfg(target_os = "linux")]
pub mod wayland;

/// Senha temporária: 8 caracteres sem ambiguidade (sem 0/O, 1/l/I).
pub fn temp_password() -> String {
    use rand::Rng;
    const A: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut r = rand::thread_rng();
    (0..8).map(|_| A[r.gen_range(0..A.len())] as char).collect()
}
