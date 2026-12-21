// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Stringari Design System aplicado ao egui (compartilhado pelos produtos Stringari).
//!
//! Fonte: o design system da Stringari (tokens claro e escuro, Montserrat para a interface,
//! Source Code Pro para dados e rótulos, roxo como ação e rosa como destaque) e os seus
//! componentes (Button, Card, Badge, BraceLabel, Switch, Tabs, CopyButton, HoldButton,
//! SlideToConfirm, Dialog e Toast), desenhados aqui no tamanho de um app de computador.
//! Nenhum componente usa cor crua: tudo passa por `Palette`.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Shadow,
    Stroke, TextStyle, Vec2,
};

use crate::icons::{self, Icon};

/// Tokens semânticos (nomes do design system em comentário).
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,            // bg/app
    pub chrome: Color32,        // barra de título, status
    pub surface: Color32,       // bg/surface
    pub panel: Color32,         // bg/panel
    pub sunken: Color32,        // bg/sunken
    pub hover: Color32,         // bg/hover
    pub selected: Color32,      // bg/selected
    pub border: Color32,        // border/default
    pub border_strong: Color32, // border/strong
    pub text: Color32,          // text/primary
    pub text2: Color32,         // text/secondary
    pub muted: Color32,         // text/muted
    pub line_no: Color32,
    pub line_active: Color32,
    pub accent: Color32,      // accent/fill
    pub accent_text: Color32, // accent/text
    pub focus: Color32,       // focus/ring
    pub on_accent: Color32,   // text/on-accent
    pub ai: Color32,          // ai/fill
    pub ai_text: Color32,     // ai/text
    pub ai_subtle: Color32,   // ai/subtle
    pub ai_border: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub row_alt: Color32,
    // Estados (biblioteca de componentes, out/2026)
    pub raised: Color32,         // menus, popovers e diálogos
    pub pressed: Color32,        // bg/pressed
    pub dis_text: Color32,       // text/disabled
    pub dis_bg: Color32,         // bg/disabled
    pub accent_hover: Color32,   // accent/hover
    pub accent_pressed: Color32, // accent/pressed
    pub success_bg: Color32,
    pub danger_fill: Color32, // fundo do botão de perigo
    pub danger_border: Color32,
    pub scrim: Color32,
    // sintaxe SQL
    pub kw: Color32,
    pub func: Color32,
    pub string: Color32,
    pub num: Color32,
    pub ty: Color32,
    pub comment: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Roxo oficial da marca: superfícies da marca nos dois temas.
pub const ROXO: Color32 = hex(0x4F4394);

pub const DARK: Palette = Palette {
    dark: true,
    bg: hex(0x14111F),
    chrome: hex(0x1A1628),
    surface: hex(0x1E1A2E),
    panel: hex(0x221E33),
    sunken: hex(0x272138),
    hover: hex(0x272138),
    selected: hex(0x393057),
    border: hex(0x352F4C),
    border_strong: hex(0x7F76A0),
    text: hex(0xF4F2FB),
    text2: hex(0xADA6C4),
    muted: hex(0x9A93B4),
    line_no: hex(0x6B6585),
    line_active: hex(0x25213A),
    accent: hex(0x6F60C8),
    accent_text: hex(0xB8AFE8),
    focus: hex(0xB8AFE8),
    on_accent: hex(0xFFFFFF),
    ai: hex(0xD33765),
    ai_text: hex(0xF58BAA),
    ai_subtle: hex(0x43192A),
    ai_border: hex(0x7A2A45),
    success: hex(0x7FD1A8),
    warning: hex(0xE9B65A),
    warning_bg: hex(0x3A2B0F),
    danger: hex(0xF58BAA),
    danger_bg: hex(0x43192A),
    row_alt: hex(0x1A1727),
    raised: hex(0x1E1A2E),
    pressed: hex(0x393057),
    dis_text: hex(0x6F6791),
    dis_bg: hex(0x2C273E),
    accent_hover: hex(0x5D4FB0),
    accent_pressed: hex(0x4F4394),
    success_bg: hex(0x16332A),
    danger_fill: hex(0xB02A52),
    danger_border: hex(0x7A2A45),
    scrim: Color32::from_rgba_premultiplied(5, 4, 10, 173),
    kw: hex(0x9A92C9),
    func: hex(0xF08DAA),
    string: hex(0x6FD49B),
    num: hex(0xE0A64A),
    ty: hex(0x5ED3DB),
    comment: hex(0x7E7896),
};

pub const LIGHT: Palette = Palette {
    dark: false,
    bg: hex(0xFBFAFC),
    chrome: hex(0xF6F4FA),
    surface: hex(0xFFFFFF),
    panel: hex(0xFBFAFC),
    sunken: hex(0xF1EFFA),
    hover: hex(0xF1EFFA),
    selected: hex(0xE4E1F3),
    border: hex(0xE3E0EE),
    border_strong: hex(0x8C85A6),
    text: hex(0x1E1A2E),
    text2: hex(0x5D5870),
    muted: hex(0x75708A),
    line_no: hex(0x9A95AD),
    line_active: hex(0xF6F4FA),
    accent: hex(0x4F4394),
    accent_text: hex(0x4F4394),
    focus: hex(0x4F4394),
    on_accent: hex(0xFFFFFF),
    ai: hex(0xD33765),
    ai_text: hex(0xB02A52),
    ai_subtle: hex(0xFBE6EC),
    ai_border: hex(0xF2B3C6),
    success: hex(0x2A7354),
    warning: hex(0x9A6200),
    warning_bg: hex(0xFBF0DC),
    danger: hex(0xB02A52),
    danger_bg: hex(0xFBE6EC),
    row_alt: hex(0xFBFAFC),
    raised: hex(0xFFFFFF),
    pressed: hex(0xE4E1F3),
    dis_text: hex(0x9A92C9),
    dis_bg: hex(0xF1EFFA),
    accent_hover: hex(0x3F3577),
    accent_pressed: hex(0x332B61),
    success_bg: hex(0xE3F2EA),
    danger_fill: hex(0xB02A52),
    danger_border: hex(0xF2B3C6),
    scrim: Color32::from_rgba_premultiplied(14, 12, 22, 122), // tinta a 48%
    kw: hex(0x4F4394),
    func: hex(0xB02A52),
    string: hex(0x2A7354),
    num: hex(0x9A6200),
    ty: hex(0x3F3577),
    comment: hex(0x75708A),
};

pub fn pal(ui: &egui::Ui) -> Palette {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}

pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

/// Raios do design system.
pub mod radius {
    pub const XS: u8 = 4;
    pub const SM: u8 = 6;
    pub const MD: u8 = 8;
    pub const LG: u8 = 12;
    pub const XL: u8 = 20;
}

pub const MEDIUM: &str = "montserrat-medium";
pub const SEMIBOLD: &str = "montserrat-semibold";

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    };
    add(
        &mut fonts,
        "montserrat",
        include_bytes!("../../../assets/fonts/Montserrat-Regular.ttf"),
    );
    add(
        &mut fonts,
        MEDIUM,
        include_bytes!("../../../assets/fonts/Montserrat-Medium.ttf"),
    );
    add(
        &mut fonts,
        SEMIBOLD,
        include_bytes!("../../../assets/fonts/Montserrat-SemiBold.ttf"),
    );
    add(
        &mut fonts,
        "sourcecode",
        include_bytes!("../../../assets/fonts/SourceCodePro-Regular.ttf"),
    );

    // As fontes padrão ficam como reserva (símbolos e outros alfabetos).
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mono_fallback = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    let with = |first: &str, rest: &[String]| {
        let mut v = vec![first.to_string()];
        v.extend(rest.iter().cloned());
        v
    };
    fonts
        .families
        .insert(FontFamily::Proportional, with("montserrat", &fallback));
    fonts
        .families
        .insert(FontFamily::Monospace, with("sourcecode", &mono_fallback));
    fonts
        .families
        .insert(FontFamily::Name(MEDIUM.into()), with(MEDIUM, &fallback));
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), with(SEMIBOLD, &fallback));
    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    let p = if dark { DARK } else { LIGHT };
    let mut style = (*ctx.global_style()).clone();
    style.visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    // Escala tipográfica: base da UI 13 px (ui/md), mono 13 no editor (code/md).
    style.text_styles = [
        (TextStyle::Heading, semibold(20.0)),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, medium(13.0)),
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Monospace, mono(13.0)),
    ]
    .into();

    // Espaçamento base 4; controles de 28 px.
    let s = &mut style.spacing;
    s.item_spacing = Vec2::new(8.0, 4.0);
    s.button_padding = Vec2::new(10.0, 5.0);
    s.interact_size = Vec2::new(28.0, 28.0);
    s.window_margin = Margin::same(20);
    s.menu_margin = Margin::same(4);
    s.indent = 16.0;
    s.icon_width = 14.0;
    s.icon_spacing = 6.0;
    s.combo_width = 160.0;
    s.scroll.bar_width = 8.0;
    s.scroll.floating = true;

    let v = &mut style.visuals;
    v.dark_mode = dark;
    v.override_text_color = None;
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(radius::XL);
    v.menu_corner_radius = CornerRadius::same(radius::MD);
    // Elevação 2 (diálogos) e 1 (menus), conforme a biblioteca "Menus e sobreposições".
    v.window_fill = p.raised;
    v.window_shadow = if dark {
        Shadow { offset: [0, 24], blur: 64, spread: 0, color: Color32::from_black_alpha(150) }
    } else {
        Shadow { offset: [0, 24], blur: 56, spread: 0, color: Color32::from_rgba_unmultiplied(19, 22, 27, 56) }
    };
    v.popup_shadow = if dark {
        Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(128) }
    } else {
        Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_rgba_unmultiplied(19, 22, 27, 31) }
    };
    v.extreme_bg_color = p.surface;
    v.text_edit_bg_color = Some(p.surface);
    v.faint_bg_color = p.row_alt;
    v.code_bg_color = p.sunken;
    v.hyperlink_color = p.accent_text;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = if dark {
        alpha(p.accent, 0.45)
    } else {
        alpha(p.accent, 0.22)
    };
    v.selection.stroke = Stroke::new(1.0, p.focus);
    v.striped = true;
    v.collapsing_header_frame = false;
    v.button_frame = true;
    v.indent_has_left_vline = false;

    let r = CornerRadius::same(radius::SM);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text2);
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = p.surface;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = r;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.selected;
    w.active.weak_bg_fill = p.selected;
    w.active.bg_stroke = Stroke::new(1.0, p.focus);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;

    w.open = w.hovered;

    ctx.set_global_style(style);
}

// ---------------------------------------------------------------------------------------
// Componentes

/// Anel de foco do design system: 2 px do fundo e 2 px de roxo por fora do controle.
pub fn focus_ring(ui: &egui::Ui, rect: egui::Rect, radius: u8) {
    let p = pal(ui);
    ui.painter().rect_stroke(
        rect.expand(2.0),
        CornerRadius::same(radius.saturating_add(2)),
        Stroke::new(2.0, p.focus),
        egui::StrokeKind::Outside,
    );
}

/// Cores de um botão: fundo, fundo com o mouse, fundo apertado, texto e borda.
#[derive(Clone, Copy)]
struct ButtonColors {
    fill: Color32,
    hover: Color32,
    press: Color32,
    fg: Color32,
    stroke: Stroke,
}

fn button_with_icon(ui: &mut egui::Ui, icon: Option<Icon>, text: &str, c: ButtonColors, hint: Option<&str>) -> egui::Response {
    let font = semibold(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, c.fg);
    let hint_galley = hint.map(|h| ui.painter().layout_no_wrap(h.to_string(), mono(11.0), alpha(c.fg, 0.8)));
    let icon_w = if icon.is_some() { 14.0 + 6.0 } else { 0.0 };
    let hint_w = hint_galley.as_ref().map_or(0.0, |g| g.size().x + 6.0);
    let pad = if text.is_empty() { 7.0 } else { 12.0 };
    let w = pad * 2.0 + icon_w + galley.size().x + hint_w - if text.is_empty() && icon.is_some() { 6.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let down = resp.is_pointer_button_down_on();
        let fill = if down { c.press } else if resp.hovered() { c.hover } else { c.fill };
        // Apertado: encolhe um pouco (scale .98 do design system).
        let r = if down { rect.shrink2(Vec2::new(rect.width() * 0.01, rect.height() * 0.01)) } else { rect };
        ui.painter().rect(r, CornerRadius::same(radius::MD), fill, c.stroke, egui::StrokeKind::Inside);
        let mut x = rect.left() + pad;
        if let Some(i) = icon {
            let ir = egui::Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), Vec2::splat(14.0));
            icons::paint(ui.painter(), ir, i, c.fg);
            x += icon_w;
        }
        ui.painter().galley(egui::pos2(x, rect.center().y - galley.size().y / 2.0), galley.clone(), c.fg);
        x += galley.size().x + 6.0;
        if let Some(h) = hint_galley {
            ui.painter().galley(egui::pos2(x, rect.center().y - h.size().y / 2.0), h, c.fg);
        }
        if resp.has_focus() {
            focus_ring(ui, rect, radius::MD);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Ação principal (roxo; escurece um passo com o mouse e outro ao apertar).
pub fn primary(ui: &mut egui::Ui, icon: Option<Icon>, text: &str, hint: Option<&str>) -> egui::Response {
    let p = pal(ui);
    let c = ButtonColors { fill: p.accent, hover: p.accent_hover, press: p.accent_pressed, fg: p.on_accent, stroke: Stroke::NONE };
    button_with_icon(ui, icon, text, c, hint)
}

/// Secundário: contorno roxo de 1,5 px e texto roxo; com o mouse, fundo lavanda.
pub fn secondary(ui: &mut egui::Ui, icon: Option<Icon>, text: &str) -> egui::Response {
    let p = pal(ui);
    let c = ButtonColors { fill: p.surface, hover: p.hover, press: p.selected, fg: p.accent_text, stroke: Stroke::new(1.5, p.accent_text) };
    button_with_icon(ui, icon, text, c, None)
}

/// Fantasma: só o texto roxo; com o mouse, fundo lavanda.
pub fn ghost(ui: &mut egui::Ui, icon: Option<Icon>, text: &str) -> egui::Response {
    let p = pal(ui);
    let c = ButtonColors { fill: Color32::TRANSPARENT, hover: p.hover, press: p.selected, fg: p.accent_text, stroke: Stroke::NONE };
    button_with_icon(ui, icon, text, c, None)
}

/// Destaque (rosa): o lado emocional da marca. Só em títulos e botões (contraste 4,7:1).
pub fn ai_subtle(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    let c = ButtonColors { fill: p.ai_subtle, hover: p.ai_subtle, press: p.ai_border, fg: p.ai_text, stroke: Stroke::NONE };
    button_with_icon(ui, Some(Icon::Spark), text, c, None)
}

/// Destaque cheio (rosa).
pub fn ai_primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    let c = ButtonColors { fill: p.ai, hover: p.danger_fill, press: p.danger_fill, fg: p.on_accent, stroke: Stroke::NONE };
    button_with_icon(ui, Some(Icon::Spark), text, c, None)
}

pub fn danger_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    let c = ButtonColors { fill: p.danger_fill, hover: lighten(p.danger_fill, p.dark), press: lighten(lighten(p.danger_fill, p.dark), p.dark), fg: p.on_accent, stroke: Stroke::NONE };
    button_with_icon(ui, None, text, c, None)
}

/// Perigo sutil: ações destrutivas secundárias ("Descartar", "Remover do arquivo").
pub fn danger_subtle(ui: &mut egui::Ui, icon: Option<Icon>, text: &str) -> egui::Response {
    let p = pal(ui);
    let c = ButtonColors { fill: Color32::TRANSPARENT, hover: p.danger_bg, press: p.danger_bg, fg: p.danger, stroke: Stroke::new(1.0, p.danger_border) };
    button_with_icon(ui, icon, text, c, None)
}

fn lighten(c: Color32, dark: bool) -> Color32 {
    let f = |x: u8| if dark { x.saturating_add(18) } else { (x as f32 * 0.9) as u8 };
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// Primário com ícone.
pub fn primary_icon(ui: &mut egui::Ui, icon: Icon, text: &str) -> egui::Response {
    primary(ui, Some(icon), text, None)
}

/// Interruptor elástico (aplica na hora, sem "Salvar"): a borda da frente do botão chega
/// primeiro e a de trás alcança com uma mola, como o Switch do design system.
pub fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let p = pal(ui);
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), p.text);
    let (tw, th) = (40.0, 24.0);
    let w = tw + if label.is_empty() { 0.0 } else { 10.0 + galley.size().x };
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let ctx = ui.ctx();
    // Cada borda tem a sua animação: a da frente rápida, a de trás com mola.
    let right_edge = ctx.animate_bool_with_time_and_easing(resp.id.with("d"), *on, if *on { 0.2 } else { 0.48 }, if *on { egui::emath::easing::cubic_out } else { egui::emath::easing::back_out });
    let left_edge = ctx.animate_bool_with_time_and_easing(resp.id.with("e"), *on, if *on { 0.48 } else { 0.2 }, if *on { egui::emath::easing::back_out } else { egui::emath::easing::cubic_out });
    let t = ctx.animate_bool(resp.id, *on);
    let track = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - th / 2.0), Vec2::new(tw, th));
    let off = p.border_strong;
    let fill = Color32::from_rgb(
        egui::lerp(off.r() as f32..=p.accent.r() as f32, t) as u8,
        egui::lerp(off.g() as f32..=p.accent.g() as f32, t) as u8,
        egui::lerp(off.b() as f32..=p.accent.b() as f32, t) as u8,
    );
    ui.painter().rect_filled(track, CornerRadius::same(255), fill);
    let knob = th - 6.0;
    let travel = tw - 6.0 - knob;
    let grow = if resp.is_pointer_button_down_on() { 5.0 } else { 0.0 };
    let l = track.left() + 3.0 + travel * left_edge - if *on { grow } else { 0.0 };
    let r = track.left() + 3.0 + knob + travel * right_edge + if *on { 0.0 } else { grow };
    let k = egui::Rect::from_min_max(egui::pos2(l.min(r - knob * 0.6), track.top() + 3.0), egui::pos2(r, track.bottom() - 3.0));
    ui.painter().rect_filled(k.translate(Vec2::new(0.0, 0.5)), CornerRadius::same(255), Color32::from_black_alpha(30));
    ui.painter().rect_filled(k, CornerRadius::same(255), Color32::WHITE);
    if !label.is_empty() {
        ui.painter().galley(egui::pos2(track.right() + 10.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
    }
    if resp.has_focus() {
        focus_ring(ui, track, 12);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Abas em pílula (Tabs do design system): fundo lavanda e um indicador claro que desliza e
/// estica na direção da aba nova (a borda da frente vai primeiro).
pub fn segmented(ui: &mut egui::Ui, selected: &mut usize, items: &[&str]) -> egui::Response {
    let p = pal(ui);
    let font = semibold(12.5);
    let widths: Vec<f32> = items.iter().map(|t| ui.painter().layout_no_wrap(t.to_string(), font.clone(), p.text).size().x + 24.0).collect();
    let gap = 2.0;
    let total: f32 = widths.iter().sum::<f32>() + gap * (items.len().saturating_sub(1)) as f32 + 6.0;
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(total, 32.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(radius::MD), p.sunken);
    let mut lefts = Vec::with_capacity(items.len());
    let mut x = rect.left() + 3.0;
    for w in &widths {
        lefts.push(x);
        x += w + gap;
    }
    // Indicador: cada borda anima com o seu tempo (a da frente 0,2 s, a de trás 0,48 s).
    let cur = (*selected).min(items.len().saturating_sub(1));
    let target_l = lefts.get(cur).copied().unwrap_or(rect.left());
    let target_r = target_l + widths.get(cur).copied().unwrap_or(0.0);
    let id = resp.id;
    let prev_l = ui.ctx().data(|d| d.get_temp::<f32>(id.with("l"))).unwrap_or(target_l);
    let going_right = target_l > prev_l + 0.5;
    let going_left = target_l < prev_l - 0.5;
    let l = ui.ctx().animate_value_with_time(id.with("al"), target_l, if going_right { 0.48 } else { 0.2 });
    let r = ui.ctx().animate_value_with_time(id.with("ar"), target_r, if going_left { 0.48 } else { 0.2 });
    ui.ctx().data_mut(|d| d.insert_temp(id.with("l"), l));
    let ind = egui::Rect::from_min_max(egui::pos2(l, rect.top() + 3.0), egui::pos2(r, rect.bottom() - 3.0));
    ui.painter().rect_filled(ind.translate(Vec2::new(0.0, 1.0)), CornerRadius::same(radius::SM), Color32::from_black_alpha(if p.dark { 60 } else { 14 }));
    ui.painter().rect_filled(ind, CornerRadius::same(radius::SM), if p.dark { hex(0x3B3458) } else { p.surface });
    for (i, (label, w)) in items.iter().zip(&widths).enumerate() {
        let r = egui::Rect::from_min_size(egui::pos2(lefts[i], rect.top() + 3.0), Vec2::new(*w, 26.0));
        let ir = ui.interact(r, resp.id.with(i), egui::Sense::click());
        let active = cur == i;
        let color = if active { p.accent_text } else if ir.hovered() { p.text } else { p.text2 };
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, *label, font.clone(), color);
        if ir.has_focus() {
            focus_ring(ui, r, radius::SM);
        }
        if ir.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
            *selected = i;
            resp.mark_changed();
        }
    }
    resp
}

/// Barra de progresso (4 px). `None` = indeterminada (animada).
pub fn progress(ui: &mut egui::Ui, fraction: Option<f32>, width: f32, color: Color32) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 6.0), egui::Sense::hover());
    let track = egui::Rect::from_center_size(rect.center(), Vec2::new(width, 4.0));
    ui.painter().rect_filled(track, CornerRadius::same(2), if p.dark { p.border } else { p.pressed });
    match fraction {
        Some(f) => {
            let fill = egui::Rect::from_min_size(track.min, Vec2::new(track.width() * f.clamp(0.0, 1.0), 4.0));
            ui.painter().rect_filled(fill, CornerRadius::same(2), color);
        }
        None => {
            let t = ui.input(|i| i.time) as f32;
            let seg = width * 0.3;
            let x = (t * 0.8).fract() * (width + seg) - seg;
            let a = (track.left() + x).max(track.left());
            let b = (track.left() + x + seg).min(track.right());
            if b > a {
                ui.painter().rect_filled(egui::Rect::from_min_max(egui::pos2(a, track.top()), egui::pos2(b, track.bottom())), CornerRadius::same(2), color);
            }
            ui.ctx().request_repaint();
        }
    }
    resp
}

/// Tecla (Kbd): atalho em mono sobre fundo afundado.
pub fn kbd(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.sunken)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(radius::XS))
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| ui.label(RichText::new(text).font(mono(11.0)).color(p.text2)))
        .response
}

/// Botão quadrado só com ícone (28 px, com rótulo acessível na dica).
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, label: &str, bordered: bool) -> egui::Response {
    let p = pal(ui);
    let stroke = if bordered { Stroke::new(1.0, p.border) } else { Stroke::NONE };
    let c = ButtonColors { fill: Color32::TRANSPARENT, hover: p.hover, press: p.selected, fg: p.text2, stroke };
    button_with_icon(ui, Some(icon), "", c, None).on_hover_text(label)
}

/// Pílula de texto (contexto, tipos, contagens).
pub fn chip(
    ui: &mut egui::Ui,
    text: impl Into<String>,
    fg: Color32,
    bg: Color32,
    monospace: bool,
) -> egui::Response {
    let font = if monospace { mono(11.0) } else { medium(11.0) };
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(radius::XS))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text.into()).color(fg).font(font)).extend())
        })
        .response
}

/// Selo em pílula (Badge do design system): texto em semibold sobre o fundo do tom.
pub fn pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) -> egui::Response {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| ui.label(RichText::new(text).color(fg).font(semibold(11.0))))
        .response
}

/// Legenda em caixa alta (caption 11/600, tracking 0.06em).
pub fn caption(ui: &mut egui::Ui, text: &str) {
    let p = pal(ui);
    ui.label(
        RichText::new(text.to_uppercase())
            .color(p.muted)
            .font(semibold(11.0))
            .extra_letter_spacing(0.66),
    );
}

pub fn dot(ui: &mut egui::Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size + 2.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), size / 2.0, color);
}

pub fn field_label(ui: &mut egui::Ui, text: &str) {
    let p = pal(ui);
    ui.label(RichText::new(text).color(p.text2).font(medium(12.0)));
}

/// Marca do produto: ícone em branco sobre o roxo.
pub fn logo(ui: &mut egui::Ui, size: f32, mark: Icon) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same((size * 0.25) as u8),
        p.accent,
    );
    icons::paint(
        ui.painter(),
        rect.shrink(size * 0.16),
        mark,
        Color32::WHITE,
    );
    resp
}

pub fn cmd_key() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl+"
    }
}

/// Moldura de painel/cartão (bg/surface, borda, raio lg).
pub fn card_frame(p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(radius::LG))
}

// ---------------------------------------------------------------------------------------
// Componentes do design system da Stringari (Badge, BraceLabel, CopyButton, HoldButton,
// SlideToConfirm, Toast e Dialog), no tamanho de um app de computador.

/// Tons do Badge.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Brand,
    Accent,
    Success,
    Warning,
    Neutral,
    Solid,
}

/// Selo (Badge): pílula de 22 px com ponto opcional.
pub fn badge(ui: &mut egui::Ui, text: &str, tone: Tone, dot: bool) -> egui::Response {
    let p = pal(ui);
    let (bg, fg) = match tone {
        Tone::Brand => (p.selected, p.accent_text),
        Tone::Accent => (p.ai_subtle, p.ai_text),
        Tone::Success => (p.success_bg, p.success),
        Tone::Warning => (p.warning_bg, p.warning),
        Tone::Neutral => (p.sunken, p.text2),
        Tone::Solid => (p.accent, p.on_accent),
    };
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if dot {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(6.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.0, fg);
                }
                ui.label(RichText::new(text).color(fg).font(semibold(11.5)));
            });
        })
        .response
}

/// O rótulo entre chaves da marca, em Source Code Pro: `{ SEU ID }`. No máximo um por peça.
pub fn brace_label(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    ui.label(
        RichText::new(format!("{{ {} }}", text.to_uppercase()))
            .font(mono(12.0))
            .extra_letter_spacing(1.0)
            .color(color),
    )
}

/// Copiar e confirmar no próprio botão (CopyButton): o ícone vira um visto e o texto troca
/// por `done` durante 1,8 s. Fundo lavanda, texto roxo. Devolve `true` no clique.
pub fn copy_button(ui: &mut egui::Ui, label: &str, done: &str, value: &str) -> bool {
    copy_button_impl(ui, label, done, value, false)
}

/// [`copy_button`] sobre a superfície roxa da marca: lavanda com texto roxo nos dois temas.
pub fn copy_button_on_brand(ui: &mut egui::Ui, label: &str, done: &str, value: &str) -> bool {
    copy_button_impl(ui, label, done, value, true)
}

fn copy_button_impl(ui: &mut egui::Ui, label: &str, done: &str, value: &str, brand: bool) -> bool {
    let mut p = pal(ui);
    if brand {
        p = LIGHT;
        p.sunken = hex(0xF1EFFA);
        p.selected = hex(0xE4E1F3);
        p.accent_text = ROXO;
    }
    let id = ui.next_auto_id().with("copiar");
    let now = ui.input(|i| i.time);
    let at: Option<f64> = ui.ctx().data(|d| d.get_temp(id));
    let copied = at.is_some_and(|t| now - t < 1.8);
    if copied {
        ui.ctx().request_repaint_after_secs(0.1);
    }
    let pop = ui.ctx().animate_bool_with_time_and_easing(id.with("pop"), copied, 0.48, egui::emath::easing::back_out);
    let text = if copied { done } else { label };
    let fg = if copied { p.success } else { p.accent_text };
    let galley = ui.painter().layout_no_wrap(text.to_string(), semibold(13.0), fg);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(12.0 + 16.0 + 8.0 + galley.size().x + 14.0, 32.0), egui::Sense::click());
    let fill = if copied {
        p.success_bg
    } else if resp.is_pointer_button_down_on() || resp.hovered() {
        p.selected
    } else {
        p.sunken
    };
    ui.painter().rect_filled(rect, CornerRadius::same(radius::MD), fill);
    // O ícone de copiar encolhe e some; o visto cresce no lugar, com uma mola.
    let c = egui::pos2(rect.left() + 12.0 + 8.0, rect.center().y);
    let s_copy = 16.0 * (1.0 - 0.6 * pop.clamp(0.0, 1.0));
    let s_ok = 16.0 * (0.4 + 0.6 * pop);
    if pop < 0.95 {
        icons::paint(ui.painter(), egui::Rect::from_center_size(c, Vec2::splat(s_copy)), Icon::Copy, alpha(fg, 1.0 - pop.clamp(0.0, 1.0)));
    }
    if pop > 0.05 {
        icons::paint(ui.painter(), egui::Rect::from_center_size(c, Vec2::splat(s_ok)), Icon::Check, alpha(fg, pop.clamp(0.0, 1.0)));
    }
    ui.painter().galley(egui::pos2(rect.left() + 12.0 + 16.0 + 8.0, rect.center().y - galley.size().y / 2.0), galley, fg);
    if resp.has_focus() {
        focus_ring(ui, rect, radius::MD);
    }
    let clicked = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    if clicked {
        ui.ctx().copy_text(value.to_string());
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
    }
    clicked
}

/// Segurar para confirmar o que não tem volta (HoldButton). Soltar antes cancela; o
/// preenchimento mostra quanto falta. Pelo teclado, segurar Espaço ou Enter. Devolve `true`
/// uma vez, quando completa. Use no lugar de um diálogo de confirmação, não em cima dele.
pub fn hold_button(ui: &mut egui::Ui, text: &str, holding: &str, done: &str) -> bool {
    let p = pal(ui);
    let id = ui.next_auto_id().with("segurar");
    let now = ui.input(|i| i.time);
    let font = semibold(13.0);
    let widest = [text, holding, done]
        .iter()
        .map(|t| ui.painter().layout_no_wrap(t.to_string(), font.clone(), p.danger).size().x)
        .fold(0.0, f32::max);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(14.0 + 16.0 + 8.0 + widest + 14.0, 32.0), egui::Sense::click_and_drag());
    let keys = resp.has_focus() && ui.input(|i| i.key_down(egui::Key::Space) || i.key_down(egui::Key::Enter));
    let pressing = resp.is_pointer_button_down_on() || keys;
    // Estado: início da pressão e momento em que completou.
    let (start, finished): (Option<f64>, Option<f64>) = ui.ctx().data(|d| d.get_temp(id)).unwrap_or((None, None));
    let hold = 1.2;
    let mut fired = false;
    let (start, finished) = match (start, finished) {
        (_, Some(f)) if now - f < 1.8 => (None, Some(f)),
        (None, _) if pressing => (Some(now), None),
        (Some(s), _) if pressing && now - s >= hold => {
            fired = true;
            (None, Some(now))
        }
        (Some(s), _) if pressing => (Some(s), None),
        _ => (None, None),
    };
    ui.ctx().data_mut(|d| d.insert_temp(id, (start, finished)));
    let fraction = match (start, finished) {
        (_, Some(_)) => 1.0,
        (Some(s), _) => ((now - s) / hold) as f32,
        _ => 0.0,
    };
    let shown = ui.ctx().animate_value_with_time(id.with("f"), fraction, if start.is_some() { 0.0 } else { 0.32 });
    if start.is_some() || finished.is_some() || shown > 0.0 {
        ui.ctx().request_repaint();
    }
    let label = if finished.is_some() { done } else if start.is_some() { holding } else { text };
    let paint_face = |painter: &egui::Painter, fg: Color32| {
        let c = egui::pos2(rect.left() + 14.0 + 8.0, rect.center().y);
        icons::paint(painter, egui::Rect::from_center_size(c, Vec2::splat(15.0)), if finished.is_some() { Icon::Check } else { Icon::Trash }, fg);
        let g = painter.layout_no_wrap(label.to_string(), font.clone(), fg);
        painter.galley(egui::pos2(rect.left() + 14.0 + 16.0 + 8.0, rect.center().y - g.size().y / 2.0), g, fg);
    };
    ui.painter().rect_filled(rect, CornerRadius::same(radius::MD), p.danger_bg);
    paint_face(ui.painter(), p.danger);
    // A camada cheia (perigo, texto branco) aparece da esquerda para a direita.
    let fill_rect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + rect.width() * shown.clamp(0.0, 1.0), rect.bottom()));
    if fill_rect.width() > 0.5 {
        let clipped = ui.painter().with_clip_rect(fill_rect);
        clipped.rect_filled(rect, CornerRadius::same(radius::MD), p.danger_fill);
        paint_face(&clipped, Color32::WHITE);
    }
    if resp.has_focus() {
        focus_ring(ui, rect, radius::MD);
    }
    let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    fired
}

/// Deslizar para confirmar um compromisso, como permitir um acesso (SlideToConfirm). Soltar
/// antes do fim volta. Pelo teclado, as setas andam e End confirma. Devolve `true` uma vez.
pub fn slide_to_confirm(ui: &mut egui::Ui, text: &str, done: &str, width: f32) -> bool {
    let p = pal(ui);
    let id = ui.next_auto_id().with("deslizar");
    let h = 44.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, h), egui::Sense::click_and_drag());
    let handle = h - 8.0;
    let travel = (rect.width() - 8.0 - handle).max(1.0);
    let (mut pos, mut ok): (f32, bool) = ui.ctx().data(|d| d.get_temp(id)).unwrap_or((0.0, false));
    let mut fired = false;
    if !ok {
        if resp.dragged() {
            pos = (pos + resp.drag_delta().x / travel).clamp(0.0, 1.0);
        }
        if resp.has_focus() {
            ui.input(|i| {
                if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp) {
                    pos = (pos + 0.2).min(1.0);
                }
                if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown) {
                    pos = (pos - 0.2).max(0.0);
                }
                if i.key_pressed(egui::Key::Home) {
                    pos = 0.0;
                }
                if i.key_pressed(egui::Key::End) {
                    pos = 1.0;
                }
            });
        }
        let released = resp.drag_stopped();
        if (released && pos > 0.92) || (!resp.dragged() && pos >= 0.99) {
            ok = true;
            fired = true;
            pos = 1.0;
        } else if released {
            pos = 0.0;
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, (pos, ok)));
    // Solto, o botão volta deslizando; arrastando, acompanha o mouse.
    // Arrastando, acompanha o mouse; solto, volta (ou vai até o fim) deslizando.
    let x = ui.ctx().animate_value_with_time(id.with("x"), pos, if resp.dragged() { 0.0 } else { 0.36 });
    let track = if ok { p.success } else { p.sunken };
    ui.painter().rect_filled(rect, CornerRadius::same(radius::LG), track);
    let hx = rect.left() + 4.0 + travel * x;
    if x > 0.0 || ok {
        let fill = egui::Rect::from_min_max(rect.min, egui::pos2(hx + handle + 4.0, rect.bottom()));
        ui.painter().rect_filled(fill, CornerRadius::same(radius::LG), if ok { p.success } else { p.accent });
    }
    let label = if ok { done } else { text };
    let text_color = if ok || x > 0.0 { alpha(p.on_accent, if ok { 1.0 } else { (1.0 - x * 2.5).max(0.0) }) } else { p.accent_text };
    let text_color = if !ok && x > 0.0 { alpha(p.accent_text, (1.0 - x * 2.5).max(0.0)) } else { text_color };
    ui.painter().text(rect.center() + Vec2::new(handle / 2.0, 0.0), egui::Align2::CENTER_CENTER, label, semibold(13.5), text_color);
    let hr = egui::Rect::from_min_size(egui::pos2(hx, rect.top() + 4.0), Vec2::splat(handle));
    let rest = x == 0.0 && !ok;
    ui.painter().rect_filled(hr, CornerRadius::same(radius::MD), if rest { p.accent } else { Color32::WHITE });
    icons::paint(ui.painter(), hr.shrink(10.0), if ok { Icon::Check } else { Icon::ChevronRight }, if ok { p.success } else if rest { Color32::WHITE } else { p.accent });
    if resp.has_focus() {
        focus_ring(ui, rect, radius::LG);
    }
    if x > 0.0 && x < 1.0 && !resp.dragged() {
        ui.ctx().request_repaint();
    }
    if !ok {
        let _ = resp.on_hover_cursor(if rest { egui::CursorIcon::Grab } else { egui::CursorIcon::Grabbing });
    }
    fired
}

/// Moldura de diálogo do design system: canto de 20 px, sombra 3, margem de 24.
pub fn dialog_frame(p: &Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(radius::XL))
        .inner_margin(Margin::same(24))
        .shadow(if p.dark {
            Shadow { offset: [0, 16], blur: 40, spread: 0, color: Color32::from_black_alpha(143) }
        } else {
            Shadow { offset: [0, 16], blur: 40, spread: 0, color: Color32::from_rgba_unmultiplied(30, 26, 46, 36) }
        })
}

/// Aviso no estilo do Toast: cartão claro com borda, sombra 2 e o ícone num círculo da cor do
/// tom (sucesso, aviso, erro ou neutro).
pub fn toast(ui: &mut egui::Ui, tone: Tone, text: &str) -> egui::Response {
    let p = pal(ui);
    let (c, icon) = match tone {
        Tone::Success => (p.success_solid(), Icon::Check),
        Tone::Warning => (hex(0x9A6200), Icon::Alert),
        Tone::Accent => (p.danger_fill, Icon::Close),
        _ => (p.accent, Icon::Info),
    };
    egui::Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(radius::LG))
        .inner_margin(Margin::symmetric(14, 11))
        .shadow(if p.dark {
            Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(102) }
        } else {
            Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_rgba_unmultiplied(30, 26, 46, 20) }
        })
        .show(ui, |ui| {
            ui.set_max_width(420.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 12.0, c);
                icons::paint(ui.painter(), r.shrink(6.0), icon, Color32::WHITE);
                ui.add(egui::Label::new(RichText::new(text).size(13.0).color(p.text)).wrap());
            });
        })
        .response
}

impl Palette {
    /// Verde de ação (fundo de botão ou de ícone de sucesso), igual nos dois temas.
    pub fn success_solid(&self) -> Color32 {
        hex(0x2A7354)
    }
}
