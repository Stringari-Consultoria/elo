#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only

#[macro_use]
mod i18n;
mod i18n_en;

mod app;
mod autologin;
mod autostart;
mod empresa;
mod instance;
mod mac;
mod onboarding;
mod settings;
mod sso;
mod store;
mod term;
mod tray;
mod ui;
mod update;
mod variant;

fn main() -> eframe::Result {
    // Execução como administrador (pkexec) só para mexer no login do GDM.
    if let Some(code) = autologin::cli() {
        std::process::exit(code);
    }
    // Antes de qualquer thread ou conexão: pode executar o Elo de novo.
    #[cfg(target_os = "linux")]
    elo_core::flatpak_dbus::iniciar();
    let app_id = app_id();
    #[cfg(target_os = "linux")]
    fim_da_sessao(app_id);
    let mut viewport = egui::ViewportBuilder::default().with_title(variant::app_name()).with_app_id(app_id).with_inner_size([1100.0, 720.0]).with_min_inner_size([760.0, 520.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../packaging/icons/elo-256.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { renderer: eframe::Renderer::Wgpu, viewport, ..Default::default() };
    // Aberto pelo início automático: começa minimizado.
    // (Pela Microsoft Store, a tarefa de inicialização abre sem argumentos.)
    let background = std::env::args().any(|a| a == autostart::ARG) || store::started_by_system();
    // Já tem um Elo aberto com esta configuração: ele mostra a janela e este sai.
    let instance = match instance::claim(&settings::config_dir(), !background) {
        instance::Claim::Running => return Ok(()),
        instance::Claim::First(i) => Some(i),
        instance::Claim::Unknown => None,
    };
    eframe::run_native(variant::app_name(), options, Box::new(move |cc| {
        #[cfg(target_os = "linux")]
        let _ = TELA.set(cc.egui_ctx.clone());
        Ok(Box::new(app::EloApp::new(cc, background, instance)))
    }))
}

/// Nome do arquivo .desktop (sem a extensão): a janela usa o mesmo, para o sistema mostrar
/// o ícone certo. Como Flatpak, é o ID do Flatpak.
fn app_id() -> &'static str {
    #[cfg(target_os = "linux")]
    if let Some(id) = elo_core::flatpak::id() {
        return Box::leak(id.into_boxed_str());
    }
    if variant::client_build() { "br.com.stringari.elo-cliente" } else { "br.com.stringari.elo" }
}

/// A sessão acabou: a janela sai no próximo ciclo.
#[cfg(target_os = "linux")]
static FIM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Para acordar a janela quando a sessão acabar.
#[cfg(target_os = "linux")]
static TELA: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// Chamado pela janela a cada ciclo (também escondida): a sessão acabou? Sai.
pub fn sair_se_a_sessao_acabou() {
    #[cfg(target_os = "linux")]
    if FIM.load(std::sync::atomic::Ordering::SeqCst) {
        std::process::exit(0);
    }
}

/// Desligar, reiniciar ou sair da conta: o Elo fecha na hora (avisado pelo sistema), sem
/// esperar a tela sumir por baixo da janela. Se ela sumir antes do aviso (outro ambiente),
/// a janela perde a conexão com a tela e quebra: aí sai em silêncio, sem erro.
#[cfg(target_os = "linux")]
fn fim_da_sessao(app_id: &'static str) {
    elo_core::fim::watch(app_id, || {
        // Sai pela thread da janela, entre um quadro e outro: saindo daqui com a janela
        // desenhando, as rotinas de saída desmontavam o driver de vídeo por baixo dela
        // (falha de segmentação, e o sistema avisava que o Elo fechou com erro).
        FIM.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(ctx) = TELA.get() {
            ctx.request_repaint();
        }
        // A janela não respondeu (parada, ou ainda abrindo): nada está desenhando.
        std::thread::sleep(std::time::Duration::from_secs(2));
        std::process::exit(0);
    });
    let padrao = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let da_janela = info.location().is_some_and(|l| l.file().contains("winit"));
        let sem_tela = info.payload_as_str().is_some_and(|m| m.contains("Connection(") || m.contains("Broken pipe"));
        if da_janela && sem_tela {
            eprintln!("[sessão] a conexão com a tela acabou (fim da sessão): fechando o Elo");
            std::process::exit(0);
        }
        padrao(info)
    }));
}

