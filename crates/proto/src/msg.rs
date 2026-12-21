// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Mensagens da sessão (sempre dentro do canal cifrado).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    /// JPEG (ou `raw` RGBA quando pequeno e sem perdas).
    pub data: Vec<u8>,
    pub raw: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Teclas especiais (as de texto vão como `Text`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Key {
    Enter,
    Tab,
    Backspace,
    Delete,
    Escape,
    Space,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    F(u8),
    Shift,
    Control,
    Alt,
    Meta,
    /// Letra/dígito físico (para atalhos: Ctrl+C etc.).
    Char(char),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Input {
    /// Posição em pixels da tela remota.
    MouseMove { x: i32, y: i32 },
    MouseButton { button: Button, down: bool },
    Scroll { dx: i32, dy: i32 },
    Key { key: Key, down: bool },
    Text(String),
    /// Ctrl+Alt+Del e outros atalhos do sistema.
    SecureAttention,
    /// Rolagem em 1/120 de clique (só para anfitriões com "rolagem-fina").
    ScrollFine { dx: i32, dy: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub control: bool,
    pub clipboard: bool,
    pub files: bool,
}

impl Default for Permissions {
    fn default() -> Self {
        Self { control: true, clipboard: true, files: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    pub index: u8,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Msg {
    /// Anfitrião → visualizador, logo após o aceite.
    Welcome { name: String, os: String, monitors: Vec<Monitor>, permissions: Permissions },
    /// Visualizador → anfitrião.
    Hello { name: String, from_id: String },
    /// Início de quadro: tamanho da tela (muda se a resolução mudar).
    FrameStart { seq: u32, width: u32, height: u32, full: bool },
    Tiles(Vec<Tile>),
    /// Fim do quadro, com o cursor.
    FrameEnd { seq: u32, cursor: Option<(i32, i32)> },
    /// Visualizador confirma que desenhou (controle de fluxo).
    Ack { seq: u32 },
    Input(Input),
    Clipboard(String),
    Chat(String),
    /// Qualidade JPEG (10–95) e quadros por segundo máximos.
    Quality { jpeg: u8, fps: u8 },
    SelectMonitor(u8),
    /// Pede quadro completo.
    Refresh,
    /// `dir`: pasta de destino no anfitrião (gerenciador de arquivos); sem ela,
    /// vai para a pasta de recebidos. O visualizador sempre usa a dele.
    FileOffer { id: u32, name: String, size: u64, dir: Option<String> },
    FileAccept { id: u32 },
    FileChunk { id: u32, data: Vec<u8> },
    FileEnd { id: u32 },
    FileCancel { id: u32 },
    Permissions(Permissions),
    Ping(u64),
    Pong(u64),
    Bye(String),
    /// Visualizador pede o conteúdo de uma pasta do anfitrião ("" = pasta pessoal).
    ListDir { path: String },
    /// Resposta ao `ListDir`: caminho completo, pasta de cima e itens (ou erro).
    DirListing { path: String, parent: Option<String>, entries: Vec<DirEntry>, error: Option<String> },
    /// Visualizador pede um arquivo do anfitrião (chega como `FileOffer`).
    FileRequest { path: String },
    /// Aviso curto para mostrar ao outro lado (ex.: arquivo não encontrado).
    Notice(String),
    /// Visualizador pede para reiniciar o computador do anfitrião (exige
    /// permissão de controle). O anfitrião responde `Bye(BYE_RESTART)`.
    Restart,
    // Novas mensagens entram sempre no fim (a posição é o código na rede).
    // Só são mandadas a quem anunciou o recurso (ver `FEATURES`).
    /// Visualizador quer receber o som (recurso "audio").
    AudioStart,
    AudioStop,
    /// Anfitrião → visualizador: um pacote Opus (48 kHz, estéreo, 20 ms).
    Audio(Vec<u8>),
    /// Visualizador pede para abrir o terminal na tela do anfitrião (Prompt de
    /// Comando no Windows; exige permissão de controle; recurso "terminal").
    OpenTerminal,
    /// Visualizador → anfitrião: telas a mandar ao mesmo tempo, além da escolhida
    /// com `SelectMonitor`, cada uma numa janela de lá (recurso "multitela").
    /// Lista vazia = só a escolhida, como antes.
    Streams(Vec<u8>),
    /// Anfitrião → visualizador: os quadros e cursores seguintes são da tela
    /// `Some(n)` (uma janela à parte) ou da principal (`None`). Só é mandado
    /// para quem pediu `Streams`.
    FrameTarget(Option<u8>),
    /// Entrada vinda da janela de outra tela (posição relativa a ela).
    InputOn { monitor: u8, input: Input },
    /// Anfitrião → visualizador: a tela de lá está bloqueada e ninguém de fora
    /// a vê (GNOME com Wayland); desbloqueia com a senha do usuário de lá.
    /// `Some`: por que a última tentativa não deu. Versões antigas ignoram e
    /// ficam com o aviso `LOCKED`.
    Locked(Option<String>),
    /// Visualizador → anfitrião: a senha do usuário de lá, para desbloquear
    /// (exige permissão de controle).
    Unlock(String),
    /// Anfitrião → visualizador: a tela foi desbloqueada.
    Unlocked,
    /// Anfitrião → visualizador: a lista de telas mudou (monitor ligado ou
    /// desligado no meio do acesso). Versões antigas ignoram.
    Monitors(Vec<Monitor>),
    /// Visualizador → anfitrião: abrir um terminal de texto lá, como um
    /// acesso SSH (recurso "shell"; exige permissão de controle). Serve
    /// também quando a imagem da tela não vem (tela gráfica travada, console
    /// de texto).
    ShellOpen { cols: u16, rows: u16 },
    /// O que foi digitado no terminal (bytes, com as sequências de teclas).
    ShellInput(Vec<u8>),
    ShellResize { cols: u16, rows: u16 },
    ShellClose,
    /// Anfitrião → visualizador: saída do terminal.
    ShellOutput(Vec<u8>),
    /// Anfitrião → visualizador: o terminal acabou (motivo).
    ShellEnd(String),
    /// Visualizador → anfitrião: socorro quando a tela de lá trava (recurso
    /// "socorro"; exige permissão de controle).
    Rescue(Rescue),
}

/// Socorro para a tela travada (Linux).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rescue {
    /// Ctrl+Alt+F3: vai para um console de texto.
    TextConsole,
    /// Volta para a tela gráfica da sessão.
    GraphicConsole,
    /// Sai da sessão; o login automático entra de novo e o Elo volta junto.
    RestartSession,
    /// Alt+SysRq S, U, B: grava os dados no disco, protege o disco e
    /// reinicia pelo kernel (quando o sistema não reinicia do jeito normal).
    EmergencyReboot,
}

/// Aviso mandado junto com `Locked`, para quem acessa com uma versão que não
/// sabe desbloquear (as novas não mostram).
pub const LOCKED: &str = "a tela do outro computador está bloqueada. Atualize o Elo deste computador para desbloquear daqui com a senha do usuário de lá, ou desbloqueie no próprio computador";

/// Recursos que esta versão entende, além do básico. O anfitrião manda a
/// lista logo depois do `Welcome`, no mesmo quadro: versões antigas ignoram
/// os bytes a mais, as novas leem com `features_after`.
pub const FEATURES: &[&str] = &["audio", "unidades", "terminal", "multitela"];

/// Caminho especial do `ListDir`: lista as unidades e discos do anfitrião
/// (recurso "unidades"). Cada item vem com o caminho completo no nome.
pub const DRIVES: &str = ":unidades";

/// Codifica `Welcome` (ou outra mensagem) seguida da lista de recursos.
/// `features`: os recursos deste anfitrião (os de `FEATURES` e os que
/// dependem da máquina, como "rolagem-fina").
pub fn with_features(m: &Msg, features: &[&str]) -> Result<Vec<u8>, postcard::Error> {
    let mut v = postcard::to_stdvec(m)?;
    v.extend(postcard::to_stdvec(&features)?);
    Ok(v)
}

/// Lê a mensagem e a lista de recursos que veio depois (vazia se não veio).
pub fn features_after(bytes: &[u8]) -> Result<(Msg, Vec<String>), postcard::Error> {
    let (m, rest) = postcard::take_from_bytes::<Msg>(bytes)?;
    let feats = if rest.is_empty() { Vec::new() } else { postcard::from_bytes::<Vec<String>>(rest).unwrap_or_default() };
    Ok((m, feats))
}

/// O que quem acessa manda num `Hello` adiantado, logo depois do aperto de
/// mão (antes do `Welcome`), na lista que vai atrás da mensagem: versões
/// antigas do anfitrião ignoram o `Hello` e os bytes a mais.
/// - `proof`: certificado de técnico e assinatura do vínculo desta sessão
///   (acesso com senha a um aparelho de empresa: a senha sozinha não basta);
/// - `code`: código de suporte que o aparelho mostrou na tela (entra sem aceite).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extras {
    pub proof: Option<(Vec<u8>, Vec<u8>)>,
    pub code: Option<String>,
}

const PROOF: &str = "prova=";
const CODE: &str = "codigo=";

impl Extras {
    pub fn is_empty(&self) -> bool {
        self.proof.is_none() && self.code.is_none()
    }

    pub fn to_list(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some((cert, sig)) = &self.proof {
            v.push(format!("{PROOF}{}.{}", crate::cert::to_hex(cert), crate::cert::to_hex(sig)));
        }
        if let Some(c) = &self.code {
            v.push(format!("{CODE}{c}"));
        }
        v
    }

    pub fn from_list(list: &[String]) -> Extras {
        let mut e = Extras::default();
        for f in list {
            if let Some((cert, sig)) = f.strip_prefix(PROOF).and_then(|p| p.split_once('.')) {
                e.proof = crate::cert::from_hex(cert).zip(crate::cert::from_hex(sig));
            } else if let Some(c) = f.strip_prefix(CODE) {
                e.code = Some(c.chars().take(32).collect());
            }
        }
        e
    }
}

/// Motivo do `Bye` quando o anfitrião vai reiniciar (o visualizador reconecta).
pub const BYE_RESTART: &str = "o computador remoto está reiniciando";

/// Item de uma pasta no gerenciador de arquivos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// Segundos desde 1970 (0 = desconhecido).
    pub modified: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn welcome() -> Msg {
        Msg::Welcome { name: "pc".into(), os: "Linux".into(), monitors: Vec::new(), permissions: Permissions::default() }
    }

    #[test]
    fn features_ride_after_welcome_without_breaking_old_readers() {
        let bytes = with_features(&welcome(), FEATURES).unwrap();
        // Versão antiga: lê a mensagem e ignora o resto.
        assert_eq!(postcard::from_bytes::<Msg>(&bytes).unwrap(), welcome());
        // Versão nova: lê também os recursos.
        let (m, f) = features_after(&bytes).unwrap();
        assert_eq!(m, welcome());
        assert_eq!(f, FEATURES);
        // Anfitrião antigo (sem lista): nenhum recurso.
        let (_, f) = features_after(&postcard::to_stdvec(&welcome()).unwrap()).unwrap();
        assert!(f.is_empty());
    }

    #[test]
    fn early_hello_carries_proof_and_code_without_breaking_old_hosts() {
        let hello = Msg::Hello { name: "técnico".into(), from_id: "1".into() };
        let e = Extras { proof: Some((vec![1, 2, 3], vec![9; 64])), code: Some("482913".into()) };
        let list = e.to_list();
        let refs: Vec<&str> = list.iter().map(|s| s.as_str()).collect();
        let bytes = with_features(&hello, &refs).unwrap();
        // Anfitrião antigo: só o Hello (que ele ignora).
        assert_eq!(postcard::from_bytes::<Msg>(&bytes).unwrap(), hello);
        let (m, f) = features_after(&bytes).unwrap();
        assert_eq!(m, hello);
        assert_eq!(Extras::from_list(&f), e);
        // Lixo e recursos comuns não viram prova nem código.
        assert!(Extras::from_list(&["prova=zz.11".into(), "audio".into()]).is_empty());
    }
}
