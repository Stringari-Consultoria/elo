// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Estado do app: conexão com o servidor, convites, sessões como anfitrião e
//! como visualizador.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use elo_core::client::{self, Command, Control, Event};
use elo_core::net::ServerCfg;
use elo_core::session::{self, Handle, HostEvent, HostOptions, Listing, Remote, Transfer, ViewerEvent};
use elo_proto::msg::{Monitor, Permissions};

use crate::settings::{CompanyCfg, LocalServer, Settings, TechCfg};

/// Servidor embutido no app.
pub struct Local {
    /// Configuração com que foi iniciado (para saber se precisa reiniciar).
    pub started: LocalServer,
    pub server: Option<elo_server::Background>,
    pub error: Option<String>,
    /// Impressão digital do certificado (os outros computadores colam nas configurações).
    pub fingerprint: String,
    /// IP deste computador na rede, para os outros conectarem.
    pub lan_ip: Option<String>,
}

impl Local {
    fn start(cfg: &LocalServer) -> Self {
        let mut l = Local { started: cfg.clone(), server: None, error: None, fingerprint: String::new(), lan_ip: None };
        if !cfg.enabled {
            return l;
        }
        let data = crate::settings::server_data_dir();
        let host = if cfg.lan { "0.0.0.0" } else { "127.0.0.1" };
        let c = elo_server::Config { listen: format!("{host}:{}", cfg.port), data: data.clone(), tls: elo_server::Tls::SelfSigned, retention_days: cfg.retention_days, trusted_proxies: Vec::new(), update: elo_server::UpdateMode::App };
        match elo_server::Background::start(c) {
            Ok(b) => {
                l.fingerprint = b.fingerprint.clone().unwrap_or_default();
                l.server = Some(b);
            }
            Err(e) => {
                // Porta ocupada por outra janela do Elo com a mesma pasta de
                // configuração: o certificado é o mesmo, então ainda conecta nela.
                l.fingerprint = elo_server::self_signed_fingerprint(&data).unwrap_or_default();
                l.error = Some(e.to_string());
            }
        }
        l.lan_ip = lan_ip();
        l
    }

    /// Endereço da rede local ("ip:porta").
    pub fn lan_address(&self) -> String {
        format!("{}:{}", self.lan_ip.as_deref().unwrap_or("IP-deste-computador"), self.started.port)
    }
}

/// IP local da interface de saída (não envia nada: UDP só escolhe a rota).
fn lan_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Connecting,
    Online(String),
    Offline(String),
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

pub struct ChatLine {
    pub mine: bool,
    pub text: String,
}

/// Reconexão automática a um computador que está reiniciando.
pub struct Reconnect {
    pub id: String,
    pub name: String,
    pub password: String,
    pub next_try: Instant,
    pub until: Instant,
}

/// Edição de um favorito: nome dado aqui e senha do acesso não assistido.
pub struct FavEdit {
    pub id: String,
    pub alias: String,
    pub password: String,
    pub show: bool,
    /// Acabou de entrar nos favoritos (o título muda).
    pub new: bool,
}

/// Gerenciador de arquivos de uma sessão: pastas do computador acessado.
#[derive(Default)]
pub struct FilesPanel {
    pub open: bool,
    pub listing: Option<Listing>,
    /// Caminho na barra (editável).
    pub path: String,
    /// Nomes selecionados na pasta atual.
    pub selected: Vec<String>,
    pub hidden: bool,
    pub loading: bool,
    /// O anfitrião lista as unidades e discos (recurso "unidades").
    pub drives: bool,
}

/// Sessão em que este computador acessa outro.
pub struct ViewSession {
    /// Senha usada (para reconectar depois de reiniciar o computador remoto).
    pub password: String,
    /// Confirmação do "Reiniciar" aberta.
    pub confirm_restart: bool,
    pub target_id: String,
    pub target_name: String,
    pub os: String,
    pub handle: Handle,
    pub remote: Arc<Mutex<Remote>>,
    pub events: Receiver<ViewerEvent>,
    pub connected: bool,
    pub waiting: bool,
    /// A senha valeu, mas a tela de lá está demorando (ex.: Wayland esperando liberar).
    pub stalled: bool,
    pub sas: String,
    pub monitors: Vec<Monitor>,
    pub monitor: u8,
    pub permissions: Permissions,
    pub chat: Vec<ChatLine>,
    pub chat_open: bool,
    pub chat_input: String,
    pub transfers: Vec<Transfer>,
    pub texture: Option<egui::TextureHandle>,
    pub tex_version: u64,
    pub ended: Option<String>,
    pub fit: bool,
    pub clipboard: bool,
    pub quality: usize,
    /// Teclado, mouse e rolagem da janela principal da sessão.
    pub input: RemoteInput,
    pub started: Instant,
    /// O outro lado sabe mandar som / estamos ouvindo / volume (0 a 1,5).
    pub audio_available: bool,
    pub audio_on: bool,
    pub volume: f32,
    /// O anfitrião rola suave (manda a rolagem em 1/120 de clique).
    pub fine_scroll: bool,
    /// Gerenciador de arquivos (painel lateral).
    pub files: FilesPanel,
    /// O anfitrião sabe abrir o terminal (recurso "terminal").
    pub terminal: bool,
    /// Escolhendo a área do print (arrastando sobre a tela remota).
    pub shot: Option<ShotSel>,
    /// O anfitrião manda várias telas ao mesmo tempo (recurso "multitela").
    pub multi: bool,
    /// Telas abertas cada uma na sua janela (além da que está na aba).
    pub split: Vec<SplitWin>,
    /// A tela de lá está bloqueada: pedindo a senha do usuário de lá.
    pub locked: Option<LockPrompt>,
    /// Terminal de texto de lá (como SSH).
    pub term: Option<crate::term::Term>,
    /// O anfitrião tem o terminal de texto (recurso "shell") e o socorro da
    /// tela travada (recurso "socorro", Linux).
    pub shell: bool,
    pub rescue: bool,
    /// A imagem da tela de lá parou de vir.
    pub blind: bool,
    /// Confirmação de um socorro que derruba a sessão.
    pub confirm_rescue: Option<elo_proto::msg::Rescue>,
    /// Orientação "Se a tela travar" aberta.
    pub rescue_help: bool,
}

/// Pedido da senha para desbloquear a tela do outro computador.
#[derive(Default)]
pub struct LockPrompt {
    pub password: String,
    /// Por que a última tentativa não deu.
    pub error: Option<String>,
    /// Senha enviada, esperando a resposta de lá.
    pub busy: bool,
}

/// O que está apertado lá a partir de uma janela, para soltar exatamente o que
/// foi apertado (mesmo que os modificadores tenham mudado ou o mouse tenha
/// saído da tela). Cada janela tem o seu.
pub struct RemoteInput {
    pub mods: egui::Modifiers,
    /// Modificadores apertados lá agora: Ctrl, Shift, Alt, Meta.
    pub held: [bool; 4],
    pub keys_down: Vec<(egui::Key, elo_proto::msg::Key)>,
    pub buttons_down: Vec<elo_proto::msg::Button>,
    /// Último movimento do mouse local sobre a tela remota.
    pub last_move: Instant,
    /// Rolagem ainda não enviada (frações de "clique" da roda, do touchpad).
    pub scroll_acc: egui::Vec2,
}

impl Default for RemoteInput {
    fn default() -> Self {
        Self { mods: egui::Modifiers::NONE, held: [false; 4], keys_down: Vec::new(), buttons_down: Vec::new(), last_move: Instant::now(), scroll_acc: egui::Vec2::ZERO }
    }
}

/// Uma tela do outro computador aberta numa janela à parte.
pub struct SplitWin {
    /// Identidade da janela (a tela em que ela abriu): continua a mesma quando
    /// ela passa a mostrar outra tela, e a janela não fecha nem sai do lugar.
    pub slot: u8,
    pub monitor: u8,
    pub texture: Option<egui::TextureHandle>,
    pub tex_version: u64,
    pub input: RemoteInput,
}

impl SplitWin {
    pub fn new(monitor: u8) -> Self {
        Self { slot: monitor, monitor, texture: None, tex_version: 0, input: RemoteInput::default() }
    }
}

/// Seleção da área do print: onde o arrasto começou (na tela daqui).
#[derive(Default)]
pub struct ShotSel {
    pub start: Option<egui::Pos2>,
}

/// Sessão em que este computador está sendo acessado.
pub struct HostSession {
    /// Sessão no servidor (liga o pedido de acesso a esta conexão).
    pub session: u64,
    pub from_id: String,
    pub from_name: String,
    pub handle: Handle,
    pub events: Receiver<HostEvent>,
    pub started: bool,
    pub sas: String,
    pub with_password: bool,
    /// Entrou com a senha temporária (ela é trocada depois).
    pub temporary: bool,
    pub permissions: Permissions,
    pub chat: Vec<ChatLine>,
    pub chat_input: String,
    pub transfers: Vec<Transfer>,
    pub ended: Option<String>,
    pub since: Instant,
    /// Chat aberto no aviso de "sendo acessado".
    pub chat_open: bool,
    /// Mandar o som deste computador.
    pub audio: bool,
}

pub struct Ask {
    pub session: u64,
    pub from_id: String,
    pub from_name: String,
    pub sas: String,
    pub reply: Sender<Option<Permissions>>,
    pub permissions: Permissions,
    pub at: Instant,
    /// Técnico aprovado pela chave da empresa (certificado conferido).
    pub verified: bool,
}

/// Atende os pedidos de acesso fora da janela. Com a senha de administrador
/// do GNOME aberta (placa NVIDIA, X11), o desenho da janela trava; se o
/// pedido esperasse a janela, ninguém conseguia acessar o computador.
pub struct Answer {
    /// Servidor e opções de anfitrião atuais (a janela atualiza a cada quadro).
    opts: Arc<Mutex<Option<(ServerCfg, HostOptions)>>>,
    started_tx: Sender<HostSession>,
    pub started: Receiver<HostSession>,
    ctx: egui::Context,
}

impl Answer {
    fn new(ctx: &egui::Context) -> Self {
        let (started_tx, started) = channel();
        Answer { opts: Arc::new(Mutex::new(None)), started_tx, started, ctx: ctx.clone() }
    }

    fn set(&self, cfg: ServerCfg, opt: HostOptions) {
        *self.opts.lock().unwrap_or_else(|e| e.into_inner()) = Some((cfg, opt));
    }

    /// Repassa os eventos da conexão com o servidor; pedidos de acesso já
    /// começam aqui, e a janela só recebe a sessão pronta.
    fn wire(&self, control: Control) -> Control {
        let (tx, rx) = channel();
        let (opts, started, ctx) = (self.opts.clone(), self.started_tx.clone(), self.ctx.clone());
        let events = control.rx;
        std::thread::Builder::new()
            .name("elo-pedidos".into())
            .spawn(move || {
                for e in events.iter() {
                    let e = match e {
                        Event::Incoming { session, secret, from_id, from_name } => {
                            let current = opts.lock().unwrap_or_else(|e| e.into_inner()).clone();
                            match current {
                                Some((cfg, opt)) => {
                                    let permissions = opt.default_permissions;
                                    let (etx, erx) = channel();
                                    let handle = session::host(cfg, session, secret, from_id.clone(), from_name.clone(), opt, etx);
                                    let h = HostSession { session, from_id, from_name, handle, events: erx, started: false, sas: String::new(), with_password: false, temporary: false, permissions, chat: Vec::new(), chat_input: String::new(), transfers: Vec::new(), ended: None, since: Instant::now(), chat_open: false, audio: true };
                                    if started.send(h).is_err() {
                                        return;
                                    }
                                    ctx.request_repaint();
                                    continue;
                                }
                                None => Event::Incoming { session, secret, from_id, from_name },
                            }
                        }
                        e => e,
                    };
                    if tx.send(e).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            })
            .expect("thread");
        Control { tx: control.tx, rx }
    }
}

pub struct EloApp {
    pub settings: Settings,
    pub status: Status,
    pub control: Control,
    pub answer: Answer,
    pub temp_password: String,
    /// Quando a senha temporária foi gerada (vale no máximo um dia).
    pub temp_since: Instant,
    /// Trocar a senha temporária a partir daqui (já foi usada).
    pub rotate_temp_at: Option<Instant>,
    pub show_temp: bool,
    pub target: String,
    pub password: String,
    pub pending_connect: Option<(String, String)>,
    pub views: Vec<ViewSession>,
    pub active_tab: usize,
    pub hosts: Vec<HostSession>,
    pub asks: Vec<Ask>,
    pub toasts: Vec<Toast>,
    pub show_settings: bool,
    pub new_permanent: String,
    pub local: Local,
    /// Teste de servidor em andamento; `true` = tem de ser este mesmo servidor.
    pub probe: Option<(Receiver<Result<String, String>>, bool)>,
    /// Resultado do último teste: (deu certo, mensagem).
    pub probe_result: Option<(bool, String)>,
    /// Boas-vindas (primeira abertura).
    pub onboarding: Option<crate::onboarding::Onboarding>,
    /// Iniciar com o computador (como está no sistema).
    pub autostart: bool,
    /// Entrar sozinho na tela de login do GDM (Linux), como está nas configurações.
    pub autologin: bool,
    /// Pedido ao sistema (pkexec) em andamento.
    pub autologin_job: Option<std::sync::mpsc::Receiver<Result<bool, String>>>,
    /// Aberto pelo início automático: minimiza no primeiro quadro.
    pub start_minimized: bool,
    /// Sessão em tela cheia (esconde as barras do Elo).
    pub fullscreen: bool,
    /// Favorito sendo editado (nome e senha).
    pub renaming: Option<FavEdit>,
    /// Ação pedida na barra da sessão (aplicada depois de desenhar).
    pub session_act: Option<crate::ui::SessAct>,
    /// Prints da tela remota: o PNG é gravado fora da interface e o
    /// resultado (arquivo, se foi copiado) volta por aqui.
    pub shots: (Sender<Result<(std::path::PathBuf, bool), String>>, Receiver<Result<(std::path::PathBuf, bool), String>>),
    /// Área de transferência dos prints: fica viva enquanto o Elo roda
    /// (no Linux a imagem some quando ela é destruída).
    pub shot_clipboard: Arc<Mutex<Option<arboard::Clipboard>>>,
    pub updater: crate::update::Updater,
    /// Aberto pelo início automático (reabre assim depois de atualizar).
    pub background: bool,
    /// Ícone na bandeja (se o sistema tiver).
    pub tray: Option<crate::tray::Tray>,
    /// Outro Elo foi aberto com esta configuração: mostrar esta janela.
    pub show_requested: Arc<std::sync::atomic::AtomicBool>,
    /// "Sair do Elo": fechar a janela encerra de verdade.
    pub quitting: bool,
    /// Já conferiu se a janela cabe no monitor.
    pub fitted: bool,
    /// Computadores reiniciando: reconecta quando voltarem.
    pub reconnects: Vec<Reconnect>,
    /// Painel do servidor aberto, com a última leitura.
    pub panel: Option<(Instant, elo_server::Stats)>,
    /// Janela escondida na bandeja.
    pub hidden: bool,
    /// Recursos do servidor ("empresas"…).
    pub features: Vec<String>,
    /// Técnico logado: empresas, computadores, pedidos de ajuda.
    pub overview: Option<Box<elo_proto::ctrl::Overview>>,
    /// Aba "Clientes" aberta (no lugar da tela inicial).
    pub clients_open: bool,
    pub tech_form: TechForm,
    pub clients: crate::empresa::ClientsUi,
    /// Elo Cliente: pedido de ajuda (`None` = nenhum; `Some(None)` = na fila;
    /// `Some(Some(nome))` = um técnico vai atender).
    pub help: Option<Option<String>>,
    pub help_text: String,
    /// Elo Cliente: código de convite sendo colado.
    pub invite_input: String,
    /// Chaves de técnico já assinadas nesta execução (não reenvia a cada painel).
    pub certified: Vec<(String, String)>,
    /// Chave dos técnicos colada para importar (outro administrador).
    pub ca_import: String,
    /// Administrador: a organização dona do servidor e os pedidos de entrada.
    pub org: Option<Box<elo_proto::ctrl::OrgInfo>>,
    /// Servidor fechado pediu o código de acesso: (organização, o código mandado não valeu).
    pub access_prompt: Option<(String, bool)>,
    pub access_input: String,
    /// Login pela conta da organização aberto no navegador (o token volta por aqui).
    pub sso_rx: Option<Receiver<Result<String, String>>>,
    /// Elo Cliente: código de suporte na tela (código, validade): o técnico
    /// aprovado que digitar entra sem aceite.
    pub support_code: Option<(String, u64)>,
    /// Técnico: conexão aberta por um código de suporte (ID, código).
    pub support_connect: Option<(String, String)>,
    /// Técnico: janela "Código de suporte" aberta (com o campo do código
    /// que a pessoa lê da tela dela, para Elo Cliente antigo).
    pub support_input: Option<String>,
    /// Técnico: código gerado para passar à pessoa (código, validade).
    pub tech_code: Option<(String, u64)>,
    /// Elo Cliente: o código do técnico sendo digitado.
    pub claim_input: String,
    /// Elo Cliente: o código do técnico valeu (código, usuário, nome,
    /// validade): só ele entra, sem aceite.
    pub tech_claim: Option<(String, String, String, u64)>,
}

/// Formulário de entrada do técnico.
#[derive(Default)]
pub struct TechForm {
    pub user: String,
    pub password: String,
    pub name: String,
    pub setup: String,
    /// O servidor não tem técnicos: criar o administrador.
    pub needs_setup: bool,
    pub busy: bool,
    /// Pedir para entrar na organização (em vez de entrar).
    pub register: bool,
    pub email: String,
    pub phone: String,
}

impl EloApp {
    pub fn new(cc: &eframe::CreationContext, background: bool, instance: Option<crate::instance::Instance>) -> Self {
        let show_requested = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Some(i) = instance {
            i.serve(cc.egui_ctx.clone(), show_requested.clone());
        }
        let mut settings = Settings::load();
        // Elo Cliente instalado pela TI com o convite num arquivo.
        if crate::variant::client_build()
            && settings.company.is_none()
            && let Some(text) = crate::variant::invite_file()
            && let Some(inv) = elo_proto::ctrl::Invite::decode(&text)
        {
            settings.company = Some(CompanyCfg { invite: text.trim().to_string(), name: inv.name, ca: inv.ca });
            settings.onboarded = true;
            settings.save();
        }
        crate::i18n::set(&settings.language);
        let client_mode = crate::variant::client_build() || settings.company.is_some();
        crate::autostart::refresh();
        stringari_ui::theme::install_fonts(&cc.egui_ctx);
        stringari_ui::theme::apply(&cc.egui_ctx, settings.dark);
        // O servidor local sobe antes do cliente, que já conecta nele.
        // O Elo Cliente não roda servidor: usa o da empresa.
        let local = Local::start(&if client_mode { LocalServer { enabled: false, ..settings.local_server.clone() } } else { settings.local_server.clone() });
        let answer = Answer::new(&cc.egui_ctx);
        let control = answer.wire(client::start_with(server_cfg(&settings, &local), settings.token, settings.device_name.clone(), identity(&settings, client_mode)));
        let local_error = local.error.clone();
        let mut app = Self {
            settings,
            status: Status::Connecting,
            control,
            answer,
            temp_password: elo_core::temp_password(),
            temp_since: Instant::now(),
            rotate_temp_at: None,
            show_temp: false,
            target: String::new(),
            password: String::new(),
            pending_connect: None,
            views: Vec::new(),
            active_tab: 0,
            hosts: Vec::new(),
            asks: Vec::new(),
            toasts: Vec::new(),
            show_settings: false,
            new_permanent: String::new(),
            local,
            probe: None,
            probe_result: None,
            onboarding: None,
            autostart: crate::autostart::enabled(),
            autologin: crate::autologin::enabled(),
            autologin_job: None,
            start_minimized: background,
            fullscreen: false,
            renaming: None,
            session_act: None,
            shots: std::sync::mpsc::channel(),
            shot_clipboard: Arc::new(Mutex::new(None)),
            updater: crate::update::Updater::default(),
            background,
            tray: crate::tray::create(&cc.egui_ctx),
            show_requested,
            quitting: false,
            fitted: false,
            hidden: false,
            reconnects: Vec::new(),
            panel: None,
            features: Vec::new(),
            overview: None,
            clients_open: false,
            tech_form: TechForm::default(),
            clients: Default::default(),
            help: None,
            help_text: String::new(),
            invite_input: String::new(),
            certified: Vec::new(),
            ca_import: String::new(),
            org: None,
            access_prompt: None,
            access_input: String::new(),
            sso_rx: None,
            support_code: None,
            tech_code: None,
            claim_input: String::new(),
            tech_claim: None,
            support_connect: None,
            support_input: None,
        };
        app.answer.set(app.server_cfg(), app.host_options());
        if !app.settings.onboarded && !app.client_mode() {
            app.onboarding = Some(crate::onboarding::Onboarding::new(&app.settings, app.autostart));
        }
        if let Some(e) = local_error {
            app.error(t!("Servidor local: {}", crate::i18n::tr_dyn(&e)));
        }
        app
    }

    /// Nova senha temporária (a anterior deixa de valer).
    pub fn new_temp_password(&mut self) {
        self.temp_password = elo_core::temp_password();
        self.temp_since = Instant::now();
        self.rotate_temp_at = None;
    }

    pub fn toast(&mut self, t: impl Into<String>) {
        self.toasts.push(Toast { text: t.into(), error: false, at: Instant::now() });
    }

    pub fn error(&mut self, t: impl Into<String>) {
        self.toasts.push(Toast { text: t.into(), error: true, at: Instant::now() });
    }

    pub fn my_id(&self) -> Option<&str> {
        match &self.status {
            Status::Online(id) => Some(id),
            _ => None,
        }
    }

    pub fn connect(&mut self, target: String, password: String) {
        let t = elo_proto::ctrl::clean_id(&target);
        if t.len() != 9 {
            self.error(t!("Digite um ID de 9 dígitos."));
            return;
        }
        if self.my_id() == Some(t.as_str()) {
            self.error(t!("Esse é o ID deste computador."));
            return;
        }
        if !matches!(self.status, Status::Online(_)) {
            self.error(t!("Sem conexão com o servidor do Elo."));
            return;
        }
        // Sem senha digitada: usa a salva no favorito.
        let password = if password.is_empty() { self.settings.saved_password(&t).unwrap_or_default().to_string() } else { password };
        self.pending_connect = Some((t.clone(), password));
        let _ = self.control.tx.send(Command::Connect { target: t });
    }

    /// Elo Cliente: só recebe conexões, pede ajuda e aceita na tela.
    pub fn client_mode(&self) -> bool {
        crate::variant::client_build() || self.settings.company.is_some()
    }

    /// Liga este computador à empresa do convite (Elo Cliente).
    pub fn join_invite(&mut self, text: &str) -> Result<(), String> {
        let inv = elo_proto::ctrl::Invite::decode(text).ok_or(t!("código de convite inválido: confira se copiou inteiro (começa com ELO)"))?;
        self.settings.company = Some(CompanyCfg { invite: text.split_whitespace().collect(), name: inv.name, ca: inv.ca });
        self.settings.onboarded = true;
        self.settings.tech = None;
        self.settings.save();
        // Sem servidor local: o da empresa.
        self.local.server = None;
        self.local = Local::start(&LocalServer { enabled: false, ..self.settings.local_server.clone() });
        self.restart_control();
        Ok(())
    }

    /// Técnico: chave deste app e o certificado dela, se um administrador já aprovou.
    pub fn tech_credential(&self) -> Option<elo_proto::secure::Credential> {
        let secret = self.settings.tech_key()?;
        let mine = elo_proto::cert::to_hex(&elo_proto::cert::public_of(&secret));
        let o = self.overview.as_ref()?;
        let cert = o.me.keys.iter().find(|k| k.key == mine && !k.cert.is_empty())?;
        let cert = elo_proto::cert::SignedCert::from_text(&cert.cert)?;
        Some(elo_proto::secure::Credential { secret, cert: cert.to_bytes() })
    }

    /// Administrador com a chave dos técnicos: aprova sozinho a chave deste
    /// próprio app e renova as aprovações perto de vencer (a mesma chave já
    /// aprovada). Chave nova de outro técnico só com o clique "Aprovar".
    pub fn auto_certify(&mut self) {
        let (Some(o), Some(ca)) = (self.overview.clone(), self.settings.ca_secret()) else { return };
        if !o.me.admin || elo_proto::cert::to_hex(&elo_proto::cert::public_of(&ca)) != o.ca {
            return;
        }
        let now = now_secs();
        let mine = self.settings.tech_key().map(|k| elo_proto::cert::to_hex(&elo_proto::cert::public_of(&k))).unwrap_or_default();
        let ca_pub = elo_proto::cert::public_of(&ca);
        for t in &o.techs {
            for k in &t.keys {
                let current = elo_proto::cert::SignedCert::from_text(&k.cert).filter(|c| c.valid(&ca_pub, now) && c.cert.user == t.user);
                let renew = current.as_ref().is_some_and(|c| c.cert.expires < now + 30 * 86_400);
                let own = t.user == o.me.user && k.key == mine && current.is_none();
                if (own || renew) && !self.certified.contains(&(t.user.clone(), k.key.clone())) {
                    self.certify(&t.user, &t.name, &k.key);
                }
            }
        }
    }

    /// Assina e manda o certificado de uma chave de técnico.
    pub fn certify(&mut self, user: &str, name: &str, key: &str) {
        let (Some(ca), Some(k)) = (self.settings.ca_secret(), elo_proto::cert::key_from_hex(key)) else { return };
        let cert = elo_proto::cert::issue(&ca, elo_proto::cert::TechCert { user: user.into(), name: name.into(), key: k, expires: now_secs() + elo_proto::cert::CERT_DAYS * 86_400 });
        self.certified.push((user.to_string(), key.to_string()));
        let _ = self.control.tx.send(Command::Manage(elo_proto::ctrl::Manage::Certify { user: user.into(), cert: cert.to_text() }));
    }

    /// Técnico: entra (ou cria o primeiro administrador).
    pub fn tech_login(&mut self) {
        let f = &mut self.tech_form;
        f.busy = true;
        let setup = f.needs_setup.then(|| f.setup.trim().to_string());
        let _ = self.control.tx.send(Command::Login { user: f.user.trim().to_string(), password: f.password.clone(), setup, name: f.name.trim().to_string() });
    }

    pub fn tech_logout(&mut self) {
        let _ = self.control.tx.send(Command::Logout);
        self.settings.tech = None;
        self.settings.save();
        self.overview = None;
        self.org = None;
        self.clients_open = false;
    }

    /// Pede para entrar na organização (nome, e-mail, telefone e senha).
    pub fn tech_register(&mut self) {
        let f = &mut self.tech_form;
        f.busy = true;
        let key = self.settings.tech_key().map(|k| elo_proto::cert::to_hex(&elo_proto::cert::public_of(&k))).unwrap_or_default();
        let r = elo_proto::ctrl::Registration { name: f.name.trim().to_string(), email: f.email.trim().to_string(), phone: f.phone.trim().to_string(), password: f.password.clone(), key };
        let _ = self.control.tx.send(Command::Register(r));
    }

    /// Entra pela conta da organização (abre o navegador quando o servidor responder).
    pub fn sso_login(&mut self) {
        self.tech_form.busy = true;
        let _ = self.control.tx.send(Command::SsoStart);
    }

    /// Manda a identidade atual ao servidor (ex.: código de acesso novo).
    pub fn send_identity(&mut self) {
        let _ = self.control.tx.send(Command::SetIdentity(identity(&self.settings, self.client_mode())));
    }

    pub fn host_options(&self) -> HostOptions {
        // Elo Cliente: nenhuma senha vale; todo acesso é aceito na tela.
        let mut passwords = if self.client_mode() { Vec::new() } else { vec![self.temp_password.as_str().into()] };
        if !self.client_mode() && self.settings.unattended
            && let Some(p) = self.settings.permanent()
        {
            passwords.push(p);
        }
        // Elo Cliente com a chave dos técnicos: só técnico aprovado pede acesso.
        let tech_ca = if self.client_mode() { self.settings.company.as_ref().and_then(|c| c.ca_key()) } else { None };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        // O código do técnico que a pessoa digitou (só ele entra) ou o código na tela.
        let (support_code, support_tech) = match self.tech_claim.as_ref().filter(|c| tech_ca.is_some() && c.3 > now) {
            Some((code, user, _, _)) => (code.clone(), user.clone()),
            None => (self.support_code.as_ref().filter(|(_, exp)| tech_ca.is_some() && *exp > now).map(|(c, _)| c.clone()).unwrap_or_default(), String::new()),
        };
        HostOptions { passwords, name: self.settings.device_name.clone(), downloads: self.settings.downloads.clone(), default_permissions: self.settings.default_permissions, restart: elo_core::platform::restart_computer, terminal: elo_core::platform::open_terminal, audio: true, id: self.my_id().unwrap_or_default().to_string(), tech_ca, support_code, support_tech, techs_direct: false, file_roots: Vec::new() }
    }

    /// Servidor em uso: o local (se ligado) ou o configurado.
    pub fn server_cfg(&self) -> ServerCfg {
        server_cfg(&self.settings, &self.local)
    }

    /// Aplica as configurações de servidor: reinicia o local se mudou e
    /// reconecta o cliente.
    /// Arquivos arrastados para a janela durante uma sessão: envia para o
    /// outro computador (para a pasta aberta no gerenciador, se houver).
    pub fn drop_files(&mut self, ctx: &egui::Context, idx: usize, area: egui::Rect) {
        let Some(v) = self.views.get_mut(idx) else { return ; };
        let (hovering, dropped) = ctx.input(|i| (!i.raw.hovered_files.is_empty(), i.raw.dropped_files.clone()));
        if hovering && v.connected {
            let p = if self.settings.dark { stringari_ui::theme::DARK } else { stringari_ui::theme::LIGHT };
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("soltar-arquivos")));
            painter.rect_filled(area, 0.0, egui::Color32::from_black_alpha(150));
            let inner = area.shrink(24.0);
            painter.rect_stroke(inner, egui::CornerRadius::same(16), egui::Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
            let who = if v.target_name.is_empty() { elo_proto::ctrl::pretty_id(&v.target_id) } else { v.target_name.clone() };
            let text = if !v.permissions.files {
                t!("O outro lado não liberou a transferência de arquivos").to_string()
            } else if let Some(l) = v.files.listing.as_ref().filter(|_| v.files.open) {
                t!("Solte para enviar para {}\n{}", who, l.path)
            } else {
                t!("Solte para enviar para {}", who)
            };
            painter.text(inner.center(), egui::Align2::CENTER_CENTER, text, stringari_ui::theme::semibold(18.0), egui::Color32::WHITE);
        }
        if dropped.is_empty() || !v.connected {
            return;
        }
        if !v.permissions.files {
            self.error(t!("O outro lado não liberou a transferência de arquivos."));
            return;
        }
        // Na lista de unidades não há pasta aberta: vai para a de recebidos.
        let dir = v.files.listing.as_ref().filter(|l| v.files.open && l.path != elo_proto::msg::DRIVES).map(|l| l.path.clone());
        let mut n = 0;
        for f in dropped {
            let path = f.path().to_path_buf();
            if path.as_os_str().is_empty() {
                continue;
            }
            let c = match &dir {
                Some(d) => session::Cmd::Upload(path, d.clone()),
                None => session::Cmd::SendFile(path),
            };
            let _ = v.handle.cmd.send(c);
            n += 1;
        }
        if n > 0 && !v.files.open {
            // Mostra o progresso.
            v.chat_open = true;
        }
    }

    /// Instala a atualização baixada e sai (o Elo novo abre sozinho).
    pub fn update_and_restart(&mut self) {
        match self.updater.install_now(self.background) {
            Ok(()) => {
                for v in &self.views {
                    v.handle.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                for h in &self.hosts {
                    h.handle.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                self.settings.save();
                self.local.server = None;
                std::process::exit(0);
            }
            Err(e) => self.error(t!("Atualização: {}", e)),
        }
    }

    /// Traz a janela de volta (da bandeja ou minimizada) para a frente.
    pub fn show_window(&mut self, ctx: &egui::Context) {
        self.hidden = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Eventos do ícone da bandeja.
    pub fn tray_tick(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.autologin_job.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.autologin_job = None;
            match r {
                Ok(true) => self.toast(t!("Entrada automática ligada. Vale a partir do próximo reinício do computador.")),
                Ok(false) => self.toast(t!("Entrada automática desligada.")),
                Err(e) => self.error(t!("Entrada automática: {}", e)),
            }
            self.autologin = crate::autologin::enabled();
        }
        if self.show_requested.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.show_window(ctx);
        }
        let id = self.my_id().map(str::to_string);
        let Some(t) = self.tray.as_mut() else { return };
        t.set_id(id.as_deref());
        let acts: Vec<_> = t.rx.try_iter().collect();
        for a in acts {
            match a {
                crate::tray::Act::Open => self.show_window(ctx),
                crate::tray::Act::CopyId => {
                    if let Some(id) = &id {
                        ctx.copy_text(elo_proto::ctrl::pretty_id(id));
                    }
                }
                crate::tray::Act::Quit => {
                    self.quitting = true;
                    // A janela precisa estar visível para receber o pedido de fechar.
                    self.show_window(ctx);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    pub fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    /// Testa o endereço público (wss://) numa thread: tem de chegar a este servidor.
    pub fn test_public(&mut self) {
        let Some(addr) = self.settings.local_server.public_ws().map(str::to_string) else { return ; };
        self.test_server(ServerCfg { address: addr, tls: true, pin: String::new() }, true);
    }

    /// Testa um servidor numa thread. `mine`: tem de ser este mesmo servidor
    /// (endereço público); senão, basta responder (servidor de outra pessoa).
    pub fn test_server(&mut self, cfg: ServerCfg, mine: bool) {
        let (token, name, access) = (self.settings.token, self.settings.device_name.clone(), self.settings.access.trim().to_string());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(client::probe_with(&cfg, &token, &name, &access));
        });
        self.probe = Some((rx, mine));
        self.probe_result = None;
    }

    /// Recolhe o resultado do teste, se já chegou.
    pub fn poll_probe(&mut self) {
        let Some((r, same)) = self.probe.as_ref().and_then(|(rx, same)| rx.try_recv().ok().map(|r| (r, *same))) else { return ; };
        self.probe = None;
        let mine = self.my_id().map(str::to_string);
        self.probe_result = Some(match r {
            Ok(id) if !same => (true, t!("Conectado. Neste servidor, este computador terá o ID {}.", elo_proto::ctrl::pretty_id(&id))),
            Ok(id) if Some(&id) == mine.as_ref() => (true, t!("Funcionando: o endereço público chega a este servidor.").into()),
            Ok(_) => (false, t!("O endereço responde, mas é outro servidor do Elo (o ID deste computador lá é diferente).").into()),
            Err(e) if e.contains("502") || e.contains("530") => (false, t!("O Cloudflare não alcançou o Elo ({}). Confira o Service da rota, nas instruções abaixo.", e)),
            Err(e) => (false, t!("Não conectou: {}", e)),
        });
    }

    /// Reinicia a conexão com o servidor (ex.: o nome do computador mudou,
    /// e ele só é enviado ao conectar).
    pub fn restart_control(&mut self) {
        let _ = self.control.tx.send(Command::Quit);
        self.control = self.answer.wire(client::start_with(self.server_cfg(), self.settings.token, self.settings.device_name.clone(), identity(&self.settings, self.client_mode())));
        self.status = Status::Connecting;
        self.overview = None;
        self.org = None;
        self.help = None;
    }

    pub fn reconnect_server(&mut self) {
        if !self.settings.local_server.same_bind(&self.local.started) {
            // Libera a porta antes de subir de novo.
            self.local.server = None;
            self.local = Local::start(&self.settings.local_server);
            if let Some(e) = &self.local.error {
                let e = t!("Servidor local: {}", crate::i18n::tr_dyn(e));
                self.error(e);
            }
        }
        self.local.started.public = self.settings.local_server.public.clone();
        if self.local.started.retention_days != self.settings.local_server.retention_days {
            self.local.started.retention_days = self.settings.local_server.retention_days;
            if let Some(s) = &self.local.server {
                s.set_retention_days(self.settings.local_server.retention_days);
            }
        }
        // O código de acesso pode ter mudado junto com o endereço.
        self.send_identity();
        let _ = self.control.tx.send(Command::Reconfigure(self.server_cfg()));
    }

    pub fn downloads(&self) -> PathBuf {
        self.settings.downloads.clone()
    }

    /// Processa eventos de rede (chamado a cada quadro).
    pub fn pump(&mut self, ctx: &egui::Context) {
        self.answer.set(self.server_cfg(), self.host_options());
        self.hosts.extend(self.answer.started.try_iter());
        let shots: Vec<_> = self.shots.1.try_iter().collect();
        for r in shots {
            match r {
                Ok((path, copied)) => {
                    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let dir = path.parent().map(|d| d.display().to_string()).unwrap_or_default();
                    self.toast(if copied { t!("Print salvo em {} ({}) e copiado.", dir, file) } else { t!("Print salvo em {} ({}).", dir, file) });
                }
                Err(e) => self.error(t!("Não foi possível salvar o print: {}", crate::i18n::tr_dyn(&e))),
            }
        }
        let evs: Vec<Event> = self.control.rx.try_iter().collect();
        for e in evs {
            match e {
                Event::Connecting => {
                    if !matches!(self.status, Status::Online(_)) {
                        self.status = Status::Connecting;
                    }
                }
                Event::Online { id } => {
                    self.status = Status::Online(id);
                    // O servidor esquece o pedido de ajuda quando a conexão cai.
                    self.help = None;
                }
                Event::Offline { reason } => {
                    self.status = Status::Offline(crate::i18n::tr_dyn(&reason));
                    self.help = None;
                }
                Event::Features(f) => self.features = f,
                Event::Company { name, ca } => {
                    let mut warn = false;
                    if let Some(c) = self.settings.company.as_mut() {
                        let mut changed = c.name != name;
                        c.name = name;
                        // Convite antigo, sem a chave: fica com a do primeiro contato.
                        if c.ca.is_empty() && elo_proto::cert::key_from_hex(&ca).is_some() {
                            c.ca = ca;
                            changed = true;
                        } else if !c.ca.is_empty() && !ca.is_empty() && c.ca != ca {
                            warn = true;
                        }
                        if changed {
                            self.settings.save();
                        }
                    }
                    if warn {
                        self.error(t!("A chave dos técnicos informada pelo servidor não é a do seu convite. Este computador continua aceitando só os técnicos do convite; se a empresa trocou a chave, peça um convite novo."));
                    }
                }
                Event::LoggedIn { user, name, admin, token } => {
                    let first = self.settings.tech.as_ref().is_none_or(|t| t.user != user || t.pending);
                    self.sso_rx = None;
                    self.settings.tech = Some(TechCfg { user, name: name.clone(), admin, token, pending: false });
                    self.settings.save();
                    self.tech_form = TechForm::default();
                    if first {
                        self.toast(t!("Você entrou como {}. A aba Clientes mostra as empresas, os computadores e os pedidos de ajuda.", name));
                    }
                }
                Event::NeedsSetup => {
                    let f = &mut self.tech_form;
                    f.busy = false;
                    f.needs_setup = true;
                    // Servidor embutido: o código está aqui mesmo.
                    if let Some(code) = self.local.server.as_ref().and_then(|s| s.setup_code()) {
                        f.setup = code;
                    }
                }
                Event::AuthError(m) => {
                    self.tech_form.busy = false;
                    // Entrada guardada que não vale mais: pede usuário e senha de novo.
                    if self.overview.is_none() && self.settings.tech.is_some() {
                        self.settings.tech = None;
                        self.settings.save();
                    }
                    if m.contains("removida") {
                        self.settings.tech = None;
                        self.settings.save();
                        self.overview = None;
                        self.clients_open = false;
                    }
                    self.error(crate::i18n::tr_dyn(&m));
                }
                Event::AccessRequired { org, wrong } => {
                    if !self.client_mode() {
                        if self.access_prompt.is_none() {
                            self.access_input = self.settings.access.clone();
                        }
                        self.access_prompt = Some((org, wrong));
                        self.show_window(ctx);
                    }
                }
                Event::Pending { user, name, token } => {
                    let first = !self.settings.tech.as_ref().is_some_and(|t| t.pending && t.user == user);
                    self.settings.tech = Some(TechCfg { user, name, admin: false, token, pending: true });
                    self.settings.save();
                    self.tech_form = TechForm::default();
                    self.sso_rx = None;
                    if first {
                        self.toast(t!("Pedido enviado. Um administrador da organização precisa aprovar a sua entrada."));
                    }
                }
                Event::Org(i) => {
                    // Pedido de entrada novo: avisa o administrador.
                    let old: Vec<String> = self.org.as_ref().map(|o| o.requests.iter().map(|r| r.user.clone()).collect()).unwrap_or_default();
                    let fresh: Vec<String> = i.requests.iter().filter(|r| !old.contains(&r.user)).map(|r| t!("{} ({}) pediu para entrar na organização", r.name, r.email)).collect();
                    if self.org.is_some() && !fresh.is_empty() {
                        for t in fresh {
                            self.toast(t);
                        }
                        self.show_window(ctx);
                    }
                    self.org = Some(i);
                }
                Event::Sso(s) => {
                    let (tx, rx) = channel();
                    let ctx2 = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::sso::run(&s));
                        ctx2.request_repaint();
                    });
                    self.sso_rx = Some(rx);
                    self.toast(t!("Abrindo o login da organização no navegador…"));
                }
                Event::SupportCode { code, expires } => {
                    self.support_code = Some((code, expires));
                    if self.help.is_none() {
                        self.help = Some(None);
                    }
                }
                Event::TechCode { code, expires } => {
                    self.tech_code = Some((code, expires));
                }
                Event::TechClaimed { code, user, name } => {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    self.tech_claim = Some((code, user, name.clone(), now + 10 * 60));
                    self.claim_input.clear();
                    self.toast(t!("{} vai entrar agora, sem precisar do seu aceite.", name));
                    self.show_window(ctx);
                }
                Event::SupportFound { code, id, name } => {
                    // Quem digitou o código do técnico (ou o técnico digitou o da tela).
                    self.support_input = None;
                    self.tech_code = None;
                    self.show_window(ctx);
                    self.toast(t!("Conectando a {}…", name));
                    self.support_connect = Some((id.clone(), code));
                    self.connect(id, String::new());
                }
                Event::HelpStatus { taken_by } => {
                    if let Some(n) = &taken_by
                        && self.help != Some(taken_by.clone())
                    {
                        self.toast(t!("{} vai atender você. Aceite quando o pedido de acesso aparecer.", n));
                        self.show_window(ctx);
                    }
                    self.help = Some(taken_by);
                }
                Event::Overview(o) => {
                    // Pedido de ajuda novo: avisa e mostra a janela.
                    let old: Vec<String> = self.overview.as_ref().map(|o| o.requests.iter().map(|r| r.device.clone()).collect()).unwrap_or_default();
                    let fresh: Vec<String> = o
                        .requests
                        .iter()
                        .filter(|r| !old.contains(&r.device) && r.taken_by.is_none())
                        .map(|r| {
                            let company = r.company.as_ref().and_then(|c| o.companies.iter().find(|x| x.id == *c)).map(|c| format!(" ({})", c.name)).unwrap_or_default();
                            t!("{}{} pediu ajuda{}", r.name, company, if r.message.is_empty() { String::new() } else { format!(": {}", r.message) })
                        })
                        .collect();
                    if self.overview.is_some() && !fresh.is_empty() {
                        for t in fresh {
                            self.toast(t);
                        }
                        self.show_window(ctx);
                    }
                    self.overview = Some(o);
                    self.auto_certify();
                }
                Event::Error(m) => {
                    self.tech_form.busy = false;
                    // Tentativa de reconexão: o computador ainda está voltando, sem alarde.
                    let retry = self.pending_connect.as_ref().is_some_and(|(t, _)| self.reconnects.iter().any(|r| &r.id == t));
                    self.pending_connect = None;
                    if !retry {
                        self.error(crate::i18n::tr_dyn(&m));
                    }
                }
                Event::WakeSent { target, relays } => {
                    let via = if relays == 0 { t!("pelo servidor").to_string() } else { t!("pelo servidor e por {} computador(es) da rede dele", relays) };
                    self.toast(t!("Pedido para ligar {} enviado {}. Pode levar um minuto; o computador precisa ter o Wake-on-LAN ligado.", elo_proto::ctrl::pretty_id(&target), via));
                }
                Event::Declined => {
                    self.pending_connect = None;
                    self.error(t!("O outro computador recusou a conexão."));
                }
                Event::SessionReady { session, secret, target_name, target_os } => {
                    let Some((target_id, password)) = self.pending_connect.take() else { continue ; };
                    // Reconexão que deu certo sai da fila.
                    self.reconnects.retain(|r| r.id != target_id);
                    let session_password = password.clone();
                    let remote = Arc::new(Mutex::new(Remote::default()));
                    let (tx, rx) = channel();
                    let my = self.my_id().unwrap_or_default().to_string();
                    let credential = self.tech_credential();
                    let code = self.support_connect.take().filter(|(t, _)| *t == target_id).map(|(_, c)| c);
                    let handle = session::viewer_with_code(self.server_cfg(), session, secret, password, my, self.settings.device_name.clone(), self.downloads(), remote.clone(), tx, target_id.clone(), credential, code);
                    let q = self.settings.quality;
                    let (jpeg, fps) = quality(q);
                    let _ = handle.cmd.send(session::Cmd::Quality { jpeg, fps });
                    self.settings.remember(&target_id, &target_name, &target_os);
                    self.settings.save();
                    self.views.push(ViewSession {
                        password: session_password,
                        confirm_restart: false,
                        target_id,
                        target_name,
                        os: target_os,
                        handle,
                        remote,
                        events: rx,
                        connected: false,
                        waiting: false,
                        stalled: false,
                        sas: String::new(),
                        monitors: Vec::new(),
                        monitor: 0,
                        permissions: Permissions::default(),
                        chat: Vec::new(),
                        chat_open: false,
                        chat_input: String::new(),
                        transfers: Vec::new(),
                        texture: None,
                        tex_version: 0,
                        ended: None,
                        fit: true,
                        clipboard: true,
                        quality: q,
                        input: RemoteInput::default(),
                        started: Instant::now(),
                        audio_available: false,
                        audio_on: true,
                        volume: 1.0,
                        fine_scroll: false,
                        files: FilesPanel::default(),
                        terminal: false,
                        shot: None,
                        multi: false,
                        split: Vec::new(),
                        locked: None,
                        term: None,
                        shell: false,
                        rescue: false,
                        blind: false,
                        confirm_rescue: None,
                        rescue_help: false,
                    });
                    self.active_tab = self.views.len();
                    self.password.clear();
                }
                Event::Incoming { session, secret, from_id, from_name } => {
                    let (tx, rx) = channel();
                    let handle = session::host(self.server_cfg(), session, secret, from_id.clone(), from_name.clone(), self.host_options(), tx);
                    self.hosts.push(HostSession { session, from_id, from_name, handle, events: rx, started: false, sas: String::new(), with_password: false, temporary: false, permissions: self.settings.default_permissions, chat: Vec::new(), chat_input: String::new(), transfers: Vec::new(), ended: None, since: Instant::now(), chat_open: false, audio: true });
                }
            }
        }
        // Login da organização no navegador terminou.
        if let Some(r) = self.sso_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.sso_rx = None;
            match r {
                Ok(id_token) => {
                    let _ = self.control.tx.send(Command::SsoLogin { id_token });
                }
                Err(e) => {
                    self.tech_form.busy = false;
                    self.error(t!("Login da organização: {}", crate::i18n::tr_dyn(&e)));
                }
            }
        }
        // Sessões como anfitrião.
        let mut show = false;
        let mut new_asks = Vec::new();
        let mut toasts = Vec::new();
        let mut rotate = false;
        for h in self.hosts.iter_mut() {
            for e in h.events.try_iter() {
                match e {
                    HostEvent::Ask { from_id, from_name, sas, reply, verified } => {
                        new_asks.push(Ask { session: h.session, from_id, from_name, sas, reply, permissions: h.permissions, at: Instant::now(), verified: verified.is_some() });
                        show = true;
                    }
                    HostEvent::Started { sas, password, from_name, verified, .. } => {
                        // O código de suporte vale uma vez.
                        if password.is_none() && verified.is_some() {
                            self.support_code = None;
                            self.tech_claim = None;
                        }
                        h.started = true;
                        h.sas = sas;
                        h.from_name = from_name;
                        h.with_password = password.is_some();
                        // A primeira da lista de `host_options` é a temporária.
                        h.temporary = password == Some(0);
                        h.since = Instant::now();
                        // Quem está aqui precisa ver o aviso de que está sendo acessado.
                        show = true;
                    }
                    HostEvent::Chat(t) => {
                        h.chat.push(ChatLine { mine: false, text: t });
                        h.chat_open = true;
                    }
                    HostEvent::File(t) => {
                        if let (true, Some(e)) = (t.finished, &t.error) {
                            toasts.push((t!("Arquivo {} não foi transferido: {}", t.name, crate::i18n::tr_dyn(e)), true));
                        } else if t.finished && t.incoming {
                            toasts.push((t!("Arquivo recebido: {}", t.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()), false));
                        }
                        upsert(&mut h.transfers, t);
                    }
                    HostEvent::AuthFailed { from_id } => toasts.push((t!("Tentativa de acesso com senha errada de {}", elo_proto::ctrl::pretty_id(&from_id)), true)),
                    HostEvent::Ended(r) => {
                        rotate |= h.temporary;
                        h.ended = Some(r);
                    }
                }
            }
        }
        // Senha temporária já usada: troca daqui a pouco (dá tempo de quem
        // caiu voltar). Quem a recebeu não volta dias depois sem aceite.
        if rotate {
            self.rotate_temp_at = Some(Instant::now() + std::time::Duration::from_secs(180));
        }
        let in_use = self.hosts.iter().any(|h| h.temporary && h.ended.is_none());
        let used = self.rotate_temp_at.is_some_and(|at| Instant::now() >= at);
        let old = self.temp_since.elapsed() > std::time::Duration::from_secs(24 * 3600);
        if !in_use && (used || old) {
            self.new_temp_password();
            if used {
                toasts.push((t!("A senha temporária foi trocada porque já foi usada.").to_string(), false));
            }
        }
        self.asks.extend(new_asks);
        if show {
            self.show_window(ctx);
        }
        let ended: Vec<String> = self.hosts.iter().filter(|h| h.ended.is_some() && h.started).map(|h| { t!("{} encerrou: {}", h.from_name, h.ended.clone().unwrap_or_default())}).collect();
        // Pedido de quem desistiu (cancelou, fechou) sai da tela.
        let gone: Vec<(u64, String, bool)> = self.hosts.iter().filter(|h| h.ended.is_some() && !h.started).map(|h| { (h.session, h.from_name.clone(), h.ended.as_deref() == Some(elo_core::session::GAVE_UP))}).collect();
        for (session, name, gave_up) in gone {
            if self.asks.iter().any(|a| a.session == session) {
                self.asks.retain(|a| a.session != session);
                if gave_up {
                    toasts.push((t!("{} cancelou o pedido de acesso.", name), false));
                }
            }
        }
        self.hosts.retain(|h| h.ended.is_none());
        for (t, e) in toasts {
            if e { self.error(t) } else { self.toast(t) }
        }
        for t in ended {
            self.toast(t);
        }
        // Sessões como visualizador.
        let mut notices = Vec::new();
        let mut learned = Vec::new();
        for v in self.views.iter_mut() {
            for e in v.events.try_iter() {
                match e {
                    ViewerEvent::Connected { name, os, sas, monitors, permissions, password } => {
                        v.connected = true;
                        v.waiting = false;
                        v.target_name = name;
                        v.os = os;
                        v.sas = sas;
                        v.monitor = monitors.iter().position(|m| m.primary).unwrap_or(0) as u8;
                        if v.monitor != 0 {
                            let _ = v.handle.cmd.send(session::Cmd::Monitor(v.monitor));
                        }
                        v.monitors = monitors;
                        v.permissions = permissions;
                        // Entrou com a senha fixa: guarda no favorito (se a de lá mudou).
                        // A temporária não: ela vale uma vez e não deve ficar salva.
                        if !v.password.is_empty() && password == Some(1) {
                            learned.push((v.target_id.clone(), v.password.clone()));
                        }
                    }
                    ViewerEvent::Stalled => v.stalled = true,
                    ViewerEvent::Waiting { sas } => {
                        v.waiting = true;
                        v.sas = sas;
                    }
                    ViewerEvent::Audio { available } => v.audio_available = available,
                    ViewerEvent::Features(f) => {
                        v.fine_scroll = f.iter().any(|x| x == "rolagem-fina");
                        v.files.drives = f.iter().any(|x| x == "unidades");
                        v.terminal = f.iter().any(|x| x == "terminal");
                        v.multi = f.iter().any(|x| x == "multitela");
                        v.shell = f.iter().any(|x| x == "shell");
                        v.rescue = f.iter().any(|x| x == "socorro");
                    }
                    ViewerEvent::Chat(t) => {
                        v.chat.push(ChatLine { mine: false, text: t });
                        v.chat_open = true;
                    }
                    ViewerEvent::File(t) => upsert(&mut v.transfers, t),
                    ViewerEvent::Permissions(p) => {
                        v.permissions = p;
                        if !p.files {
                            v.files.open = false;
                        }
                    }
                    ViewerEvent::Listing(l) => {
                        v.files.path = l.path.clone();
                        v.files.selected.clear();
                        v.files.loading = false;
                        v.files.listing = Some(l);
                    }
                    ViewerEvent::Notice(t) => notices.push(crate::i18n::tr_dyn(&t)),
                    ViewerEvent::Locked(e) => {
                        let p = v.locked.get_or_insert_with(LockPrompt::default);
                        p.busy = false;
                        p.password.clear();
                        p.error = e.map(|e| crate::i18n::tr_dyn(&e));
                    }
                    ViewerEvent::Unlocked => v.locked = None,
                    ViewerEvent::ShellOutput(data) => {
                        if let Some(t) = v.term.as_mut() {
                            t.feed(&data);
                        }
                    }
                    ViewerEvent::ShellEnd(why) => {
                        if let Some(t) = v.term.as_mut() {
                            t.end(crate::i18n::tr_dyn(&why));
                        }
                    }
                    ViewerEvent::Blind(on) => {
                        v.blind = on;
                        if on {
                            // Sem imagem de um Linux: o terminal de texto, como um SSH.
                            if v.shell && v.permissions.control && v.locked.is_none() && v.os == "Linux" {
                                match v.term.as_mut() {
                                    Some(t) if !t.shown => {
                                        t.shown = true;
                                        t.auto = true;
                                    }
                                    Some(_) => {}
                                    None => v.term = Some(crate::term::Term::new(true)),
                                }
                            }
                        } else if let Some(t) = v.term.as_mut()
                            && t.auto
                        {
                            // A imagem voltou: volta para ela (o terminal continua aberto).
                            t.shown = false;
                            t.auto = false;
                        }
                    }
                    ViewerEvent::Monitors(list) => {
                        let n = list.len() as u8;
                        v.monitors = list;
                        // A tela da aba sumiu: volta para a principal.
                        if v.monitor >= n {
                            v.monitor = v.monitors.iter().position(|m| m.primary).unwrap_or(0) as u8;
                            let _ = v.handle.cmd.send(session::Cmd::Monitor(v.monitor));
                        }
                        // Janelas de telas que sumiram fecham.
                        let before = v.split.len();
                        let main = v.monitor;
                        v.split.retain(|w| w.monitor < n && w.monitor != main);
                        if v.split.len() != before {
                            let _ = v.handle.cmd.send(session::Cmd::Split(v.split.iter().map(|w| w.monitor).collect()));
                        }
                    }
                    ViewerEvent::Ended(r) => v.ended = Some(r),
                }
            }
        }
        for t in notices {
            self.error(t);
        }
        if learned.iter().fold(false, |changed, (id, pw)| { self.settings.learn_password(id, pw) | changed}) {
            self.settings.save();
        }
        // Reconexões: tenta de 10 em 10 s enquanto o computador reinicia.
        let now = Instant::now();
        let expired: Vec<String> = self.reconnects.iter().filter(|r| now > r.until).map(|r| r.name.clone()).collect();
        self.reconnects.retain(|r| now <= r.until);
        for n in expired {
            self.error(t!("{} não voltou depois de reiniciar. Confira se ele inicia o Elo com o computador.", n));
        }
        if matches!(self.status, Status::Online(_)) && self.pending_connect.is_none()
            && let Some(r) = self.reconnects.iter_mut().find(|r| now >= r.next_try)
        {
            r.next_try = now + std::time::Duration::from_secs(10);
            let (id, pw) = (r.id.clone(), r.password.clone());
            self.pending_connect = Some((id.clone(), pw));
            let _ = self.control.tx.send(Command::Connect { target: id });
        }
        if !self.reconnects.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        // Atualizações: instala sozinho só sem sessão nem pedido em andamento.
        let idle = self.views.is_empty() && self.hosts.is_empty() && self.asks.is_empty() && self.pending_connect.is_none();
        if self.updater.tick(self.settings.auto_update, idle) {
            self.update_and_restart();
        }
        if self.updater.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        // Avisos expiram.
        self.toasts.retain(|t| t.at.elapsed().as_secs() < if t.error { 10 } else { 5 });
        let busy = !self.views.is_empty() || !self.hosts.is_empty() || !self.asks.is_empty() || matches!(self.status, Status::Connecting) || self.pending_connect.is_some();
        ctx.request_repaint_after(std::time::Duration::from_millis(if busy { 16 } else { 250 }));
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// O que o servidor deve saber deste app além do ID.
fn identity(s: &Settings, client_mode: bool) -> client::Identity {
    client::Identity {
        company: s.company.as_ref().and_then(|c| c.decoded()).map(|i| (i.company, i.key)),
        tech_token: if client_mode { None } else { s.tech.as_ref().map(|t| t.token.clone()) },
        tech_key: s.tech_key().map(|k| elo_proto::cert::to_hex(&elo_proto::cert::public_of(&k))).unwrap_or_default(),
        // O Elo Cliente entra pelo convite.
        access: if client_mode { String::new() } else { s.access.trim().to_string() },
    }
}

fn server_cfg(s: &Settings, local: &Local) -> ServerCfg {
    // Elo Cliente: o servidor da empresa, do convite.
    if let Some(i) = s.company.as_ref().and_then(|c| c.decoded()) {
        return ServerCfg { address: i.address, tls: i.tls, pin: i.pin };
    }
    if s.local_server.enabled && !crate::variant::client_build() {
        ServerCfg { address: format!("127.0.0.1:{}", s.local_server.port), tls: true, pin: local.fingerprint.clone() }
    } else {
        s.server.clone()
    }
}

fn upsert(list: &mut Vec<Transfer>, t: Transfer) {
    match list.iter_mut().find(|x| x.id == t.id && x.incoming == t.incoming) {
        // Aviso de falha sem nome: mantém o nome e o tamanho que já estavam na lista.
        Some(x) if t.name.is_empty() => {
            x.finished = t.finished;
            x.error = t.error;
        }
        Some(x) => *x = t,
        None => list.push(t),
    }
}

/// (qualidade JPEG, fps) por perfil.
pub fn quality(q: usize) -> (u8, u8) {
    match q {
        0 => (35, 24),
        2 => (85, 12),
        _ => (60, 18),
    }
}
