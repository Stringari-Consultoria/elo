// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
//! Empresas: a aba "Clientes" do técnico (pedidos de ajuda, empresas,
//! computadores, convites e técnicos), a conta de técnico nas configurações e
//! a tela do Elo Cliente (só recebe conexões e pede ajuda).

use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Vec2};
use elo_core::client::Command;
use elo_core::net::ServerCfg;
use elo_proto::ctrl::{DeviceEntry, Invite, Manage, SsoConfig, pretty_id};
use stringari_ui::icons::{self, Icon};
use stringari_ui::theme::{self, Palette, pal};

use crate::app::{EloApp, Status};
use crate::ui::{ago, big_button, card, copy, os_color};

/// Onde baixar o Elo Cliente (vai na mensagem do convite).
const DOWNLOAD: &str = "https://github.com/Stringari-Consultoria/elo/releases/latest";

/// Estado da aba Clientes.
#[derive(Default)]
pub struct ClientsUi {
    /// Empresa escolhida: `None` = todas; `Some("")` = sem empresa.
    pub company: Option<String>,
    pub search: String,
    pub edit: Option<DeviceEdit>,
    /// Nome da empresa nova sendo digitado.
    pub new_company: Option<String>,
    /// Empresa sendo renomeada: (id, nome).
    pub rename: Option<(String, String)>,
    /// Convite aberto: empresa e endereço escolhido.
    pub invite: Option<(String, usize)>,
    pub techs_open: bool,
    pub new_tech: NewTech,
    /// Confirmação de algo destrutivo: (texto, ação).
    pub confirm: Option<(String, Manage)>,
    /// Aprovar a chave de um técnico: (usuário, nome, chave).
    pub approve: Option<(String, String, String)>,
    /// Confirmar a criação de uma chave dos técnicos nova (troca a atual).
    pub new_ca: bool,
    /// Configuração da organização sendo editada.
    pub org_edit: Option<OrgEdit>,
    /// Aprovar um pedido de entrada conferindo a chave: (usuário, nome, chave).
    pub approve_member: Option<(String, String, String)>,
}

/// Organização: nome, servidor fechado e login pela conta dela.
pub struct OrgEdit {
    pub name: String,
    pub private: bool,
    pub sso: SsoConfig,
    /// Domínios separados por vírgula.
    pub domains: String,
}

/// Nome da organização anunciado pelo servidor.
pub fn org_name(features: &[String]) -> Option<String> {
    features.iter().find_map(|f| f.strip_prefix(elo_proto::ctrl::FEATURE_ORG)).map(str::to_string)
}

/// Texto do botão de login da organização, se o servidor tiver.
pub fn sso_label(features: &[String]) -> Option<String> {
    features.iter().find_map(|f| f.strip_prefix(elo_proto::ctrl::FEATURE_SSO)).map(str::to_string)
}

/// Situação de uma chave de técnico, para mostrar.
fn key_status(k: &elo_proto::ctrl::TechKey, ca: &str) -> (bool, String) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let valid = elo_proto::cert::key_from_hex(ca).and_then(|ca| elo_proto::cert::SignedCert::from_text(&k.cert).filter(|c| c.valid(&ca, now)));
    match valid {
        Some(c) => (true, t!("aprovada, vale mais {} dias", (c.cert.expires - now) / 86_400)),
        None => (false, t!("aguardando aprovação").to_string()),
    }
}

/// Código curto de uma chave pública em hex.
fn fp(hex: &str) -> String {
    elo_proto::cert::key_from_hex(hex).map(|k| elo_proto::cert::fingerprint(&k)).unwrap_or_default()
}

/// Texto da chave dos técnicos para levar a outro administrador.
const CA_PREFIX: &str = "ELOCHAVE-";

pub struct DeviceEdit {
    pub id: String,
    pub alias: String,
    pub notes: String,
    pub company: Option<String>,
}

#[derive(Default)]
pub struct NewTech {
    pub user: String,
    pub name: String,
    pub password: String,
    pub admin: bool,
}

impl EloApp {
    fn manage(&self, m: Manage) {
        let _ = self.control.tx.send(Command::Manage(m));
    }

    /// Endereços pelos quais os clientes chegam a este servidor (para o convite).
    pub fn invite_targets(&self) -> Vec<(String, ServerCfg)> {
        let mut v = Vec::new();
        let ls = &self.settings.local_server;
        if ls.enabled {
            if let Some(w) = ls.public_ws() {
                v.push((t!("pela internet ({})", w), ServerCfg { address: w.to_string(), tls: true, pin: String::new() }));
            }
            if ls.lan {
                let a = self.local.lan_address();
                v.push((t!("só na rede local ({})", a), ServerCfg { address: a, tls: true, pin: self.local.fingerprint.clone() }));
            }
        } else if !self.settings.server.address.trim().is_empty() {
            let addr = self.settings.server.address.trim();
            // Servidor do sistema nesta mesma máquina (elo-server como serviço,
            // que continua no ar quando a sessão cai): o app fala com ele por
            // 127.0.0.1, mas os clientes chegam pelo endereço público.
            let here = addr.starts_with("127.0.0.1:") || addr.starts_with("localhost:");
            match ls.public_ws() {
                Some(w) if here => v.push((t!("pela internet ({})", w), ServerCfg { address: w.to_string(), tls: true, pin: String::new() })),
                _ if here => {}
                _ => v.push((t!("servidor configurado ({})", addr), self.settings.server.clone())),
            }
        }
        v
    }

    // ── Conta de técnico (nas configurações) ──────────────────────────

    pub fn tech_section(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.label(RichText::new(t!("Conta de técnico")).font(theme::semibold(13.0)).color(p.text));
        if let Some(t) = self.settings.tech.clone().filter(|t| t.pending) {
            ui.horizontal(|ui| {
                theme::dot(ui, p.warning, 8.0);
                ui.label(RichText::new(format!("{} ({})", t.name, t.user)).size(12.5).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button(t!("Cancelar pedido")).clicked() {
                        self.tech_logout();
                    }
                });
            });
            let org = org_name(&self.features).map(|n| t!(" ({})", n)).unwrap_or_default();
            ui.add(egui::Label::new(RichText::new(t!("Pedido para entrar na organização{} enviado. Aguardando a aprovação de um administrador; você entra sozinho quando ele aprovar.", org)).size(11.5).color(p.warning)).wrap());
            if let Some(k) = self.settings.tech_key() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("Chave deste computador:")).size(11.5).color(p.text2));
                    ui.label(RichText::new(elo_proto::cert::fingerprint(&elo_proto::cert::public_of(&k))).font(theme::mono(11.5)).color(p.text));
                });
                ui.add(egui::Label::new(RichText::new(t!("O administrador pode pedir este código para conferir que o pedido é seu.")).size(11.5).color(p.muted)).wrap());
            }
            return;
        }
        if let Some(t) = self.settings.tech.clone() {
            ui.horizontal(|ui| {
                theme::dot(ui, if self.overview.is_some() { p.success } else { p.warning }, 8.0);
                ui.label(RichText::new(format!("{} ({}){}", t.name, t.user, if t.admin { t!(" · administrador") } else { "" })).size(12.5).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button(t!("Sair")).clicked() {
                        self.tech_logout();
                    }
                });
            });
            ui.label(RichText::new(t!("A aba Clientes mostra as empresas atendidas, os computadores delas e os pedidos de ajuda.")).size(11.5).color(p.muted));
            // Chave deste app: o administrador confere este código ao aprovar.
            if let Some(k) = self.settings.tech_key() {
                let public = elo_proto::cert::public_of(&k);
                let mine = elo_proto::cert::to_hex(&public);
                let status = match self.overview.as_ref() {
                    Some(o) if o.ca.is_empty() => (false, t!("a empresa ainda não criou a chave dos técnicos").to_string()),
                    Some(o) => o.me.keys.iter().find(|x| x.key == mine).map(|x| key_status(x, &o.ca)).unwrap_or((false, t!("aguardando aprovação").to_string())),
                    None => (false, String::new()),
                };
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("Chave deste computador:")).size(11.5).color(p.text2));
                    ui.label(RichText::new(elo_proto::cert::fingerprint(&public)).font(theme::mono(11.5)).color(p.text));
                });
                if !status.1.is_empty() {
                    ui.label(RichText::new(&status.1).size(11.5).color(if status.0 { p.success } else { p.warning }));
                }
                if !status.0 {
                    ui.add(egui::Label::new(RichText::new(t!("Computadores das empresas só aceitam técnicos aprovados. Peça a um administrador para aprovar esta chave em Clientes → Técnicos, conferindo o código acima.")).size(11.5).color(p.muted)).wrap());
                }
            }
            return;
        }
        if !self.features.iter().any(|f| f == "empresas") {
            ui.label(RichText::new(t!("O servidor em uso não tem contas de técnico (é de uma versão antiga ou está offline).")).size(11.5).color(p.muted));
            return;
        }
        // Servidor de uma organização: entrar pela conta dela ou pedir para participar.
        if self.features.iter().any(|f| f == "organizacao") && !self.tech_form.needs_setup {
            if let Some(n) = org_name(&self.features) {
                ui.label(RichText::new(t!("Servidor da organização {}", n)).size(12.0).color(p.text2));
            }
            if let Some(label) = sso_label(&self.features) {
                let waiting = self.sso_rx.is_some();
                if ui.add_enabled(!self.tech_form.busy && !waiting, egui::Button::new(RichText::new(&label).strong())).on_hover_text(t!("Abre o login da organização no navegador")).clicked() {
                    self.sso_login();
                }
                if waiting {
                    ui.label(RichText::new(t!("Termine o login no navegador que abriu.")).size(11.5).color(p.muted));
                }
                ui.add_space(4.0);
                ui.label(RichText::new(t!("Ou com e-mail e senha:")).size(11.5).color(p.muted));
            }
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tech_form.register, false, t!("Entrar"));
                ui.selectable_value(&mut self.tech_form.register, true, t!("Pedir para participar"));
            });
            if self.tech_form.register {
                self.register_form(ui, p);
                return;
            }
        }
        ui.label(RichText::new(t!("Para atender empresas: ver os computadores delas, os pedidos de ajuda e mandar convites do Elo Cliente.")).size(11.5).color(p.muted));
        let f = &mut self.tech_form;
        if f.needs_setup {
            ui.label(RichText::new(t!("Este servidor ainda não tem técnicos. Crie a conta de administrador com o código de primeiro acesso (aparece nos registros do servidor e no arquivo primeiro-acesso.txt da pasta de dados).")).size(11.5).color(p.warning));
            theme::field_label(ui, t!("Código de primeiro acesso"));
            ui.add(egui::TextEdit::singleline(&mut f.setup).hint_text("abcd-efgh").font(theme::mono(12.5)).desired_width(f32::INFINITY));
            theme::field_label(ui, t!("Seu nome"));
            ui.add(egui::TextEdit::singleline(&mut f.name).hint_text(t!("como aparece para os clientes")).desired_width(f32::INFINITY));
        }
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 8.0) / 2.0;
            ui.vertical(|ui| {
                ui.set_width(w);
                theme::field_label(ui, t!("Usuário"));
                ui.add(egui::TextEdit::singleline(&mut f.user).desired_width(f32::INFINITY));
            });
            ui.vertical(|ui| {
                ui.set_width(w);
                theme::field_label(ui, t!("Senha"));
                ui.add(egui::TextEdit::singleline(&mut f.password).password(true).hint_text(t!("8 caracteres ou mais")).desired_width(f32::INFINITY));
            });
        });
        let ready = !f.user.trim().is_empty() && f.password.chars().count() >= 8 && (!f.needs_setup || !f.setup.trim().is_empty());
        let label = if f.busy {
            t!("Entrando…"
        )
        } else if f.needs_setup {
            t!("Criar administrador e entrar"
        )
        } else {
            t!("Entrar"
        )
        };
        let busy = f.busy;
        if ui.add_enabled(ready && !busy, egui::Button::new(label)).clicked() {
            self.tech_login();
        }
    }

    /// Pedido para entrar na organização: quem é, para os registros.
    fn register_form(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.add(egui::Label::new(RichText::new(t!("Um administrador da organização confere os seus dados e aprova a entrada. Nome, e-mail e telefone ficam nos registros do servidor, junto com os acessos que você fizer.")).size(11.5).color(p.muted)).wrap());
        let f = &mut self.tech_form;
        theme::field_label(ui, t!("Nome completo"));
        ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 8.0) / 2.0;
            ui.vertical(|ui| {
                ui.set_width(w);
                theme::field_label(ui, t!("E-mail (também é o usuário)"));
                ui.add(egui::TextEdit::singleline(&mut f.email).desired_width(f32::INFINITY));
            });
            ui.vertical(|ui| {
                ui.set_width(w);
                theme::field_label(ui, t!("Telefone (opcional)"));
                ui.add(egui::TextEdit::singleline(&mut f.phone).desired_width(f32::INFINITY));
            });
        });
        theme::field_label(ui, t!("Senha"));
        ui.add(egui::TextEdit::singleline(&mut f.password).password(true).hint_text(t!("8 caracteres ou mais")).desired_width(f32::INFINITY));
        let ready = f.name.trim().chars().count() >= 3 && f.email.contains('@') && f.password.chars().count() >= 8;
        let busy = f.busy;
        if ui.add_enabled(ready && !busy, egui::Button::new(if busy { t!("Enviando…") } else { t!("Enviar pedido") })).clicked() {
            self.tech_register();
        }
    }

    // ── Aba Clientes ──────────────────────────────────────────────────

    pub fn clients_page(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        let Some(o) = self.overview.clone() else { return ; };
        let admin = o.me.admin;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(1040.0);
            // Cabeçalho.
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(t!("Clientes")).font(theme::semibold(22.0)).color(p.text));
                    let plural = |n: usize, um: &str, varios: &str| if n == 1 { t!("1 {}", um) } else { t!("{} {}", n, varios) };
                    let n_dev = o.devices.iter().filter(|d| d.company.is_some()).count();
                    ui.label(RichText::new(t!("{} · {} de clientes · você entrou como {}", plural(o.companies.len(), t!("empresa"), t!("empresas")), plural(n_dev, t!("computador"), t!("computadores")), o.me.name)).size(12.5).color(p.text2));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if admin && theme::secondary(ui, Some(Icon::Shield), t!("Técnicos")).clicked() {
                        self.clients.techs_open = true;
                    }
                    let waiting = self.org.as_ref().map(|o| o.requests.len()).unwrap_or(0);
                    if admin && waiting > 0 && theme::primary(ui, Some(Icon::Alert), &t!("Pedidos para participar ({})", waiting), None).clicked() {
                        self.clients.techs_open = true;
                    }
                    if theme::primary(ui, Some(Icon::Plus), t!("Nova empresa"), None).clicked() {
                        self.clients.new_company = Some(String::new());
                    }
                    let has = |f: &str| self.features.iter().any(|x| x == f);
                    let (tech_code, screen_code) = (has(elo_proto::ctrl::FEATURE_TECH_CODE), has(elo_proto::ctrl::FEATURE_SUPPORT_CODE));
                    if (tech_code || screen_code) && theme::secondary(ui, Some(Icon::Remote), t!("Código de suporte")).clicked() {
                        self.support_input = Some(String::new());
                        self.tech_code = None;
                        if tech_code {
                            let _ = self.control.tx.send(Command::TechCode);
                        }
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.clients.search).hint_text(t!("Buscar nome, ID ou observação")).desired_width(220.0));
                });
            });
            ui.add_space(16.0);

            // Pedidos de ajuda.
            if !o.requests.is_empty() {
                ui.label(RichText::new(t!("Pedidos de ajuda ({})", o.requests.len())).font(theme::semibold(14.0)).color(p.text));
                ui.add_space(6.0);
                let mut take = None;
                for r in &o.requests {
                    let company = r.company.as_ref().and_then(|c| o.companies.iter().find(|x| x.id == *c)).map(|c| c.name.clone()).unwrap_or_default();
                    egui::Frame::new().fill(theme::alpha(p.warning, 0.10)).stroke(Stroke::new(1.0, theme::alpha(p.warning, 0.45))).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            icons::icon(ui, Icon::Alert, 16.0, p.warning);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(format!("{}{}", r.name, if company.is_empty() { String::new() } else { t!(" · {}", company) })).font(theme::semibold(13.0)).color(p.text));
                                let msg = if r.message.is_empty() { t!("(sem mensagem)").to_string() } else { format!("“{}”", r.message) };
                                ui.add(egui::Label::new(RichText::new(t!("{} · {} · ID {}", msg, ago(r.since), pretty_id(&r.device))).size(12.0).color(p.text2)).wrap());
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                match &r.taken_by {
                                    Some(n) if *n != o.me.name => {
                                        ui.label(RichText::new(t!("{} está atendendo", n)).size(12.0).color(p.muted));
                                    }
                                    _ => {
                                        if theme::primary(ui, None, if r.taken_by.is_some() { t!("Conectar") } else { t!("Atender") }, None).on_hover_text(t!("Marca o pedido como seu e pede acesso ao computador (o cliente aceita na tela)")).clicked() {
                                            take = Some(r.device.clone());
                                        }
                                    }
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                }
                if let Some(d) = take {
                    self.manage(Manage::TakeRequest { device: d.clone() });
                    self.connect(d, String::new());
                }
                ui.add_space(12.0);
            }

            // Empresas (esquerda) e computadores (direita).
            let full = ui.available_width();
            let left_w = 230.0;
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(left_w);
                    let count = |c: Option<&str>| {
                        let list: Vec<&DeviceEntry> = o.devices.iter().filter(|d| c.is_none_or(|c| d.company.as_deref().unwrap_or("") == c)).collect();
                        (list.iter().filter(|d| d.online).count(), list.len())
                    };
                    let mut item = |ui: &mut egui::Ui, key: Option<String>, name: &str| {
                        let (on, all) = count(key.as_deref());
                        let sel = self.clients.company == key;
                        let r = egui::Frame::new()
                            .fill(if sel { p.selected } else { Color32::TRANSPARENT })
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.add(egui::Label::new(RichText::new(name).size(13.0).color(p.text)).truncate());
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(RichText::new(format!("{on}/{all}")).font(theme::mono(11.0)).color(p.muted)).on_hover_text(t!("online / total"));
                                    });
                                });
                            })
                            .response
                            .interact(Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if r.clicked() {
                            self.clients.company = key;
                        }
                    };
                    item(ui, None, t!("Todos os computadores"));
                    for c in &o.companies {
                        item(ui, Some(c.id.clone()), &c.name);
                    }
                    item(ui, Some(String::new()), t!("Sem empresa"));
                });
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.set_width(full - left_w - 14.0);
                    self.devices_pane(ui, &p, &o);
                });
            });
        });
    }

    fn devices_pane(&mut self, ui: &mut egui::Ui, p: &Palette, o: &elo_proto::ctrl::Overview) {
        let sel = self.clients.company.clone();
        // Cabeçalho da empresa escolhida.
        if let Some(cid) = sel.as_deref().filter(|c| !c.is_empty())
            && let Some(c) = o.companies.iter().find(|c| c.id == cid)
        {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&c.name).font(theme::semibold(16.0)).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(ui, Icon::Trash, t!("Apagar a empresa (os computadores ficam sem empresa)"), true).clicked() {
                        self.clients.confirm = Some((t!("Apagar a empresa {}? Os computadores dela ficam sem empresa e passam a aceitar conexões de qualquer um que tenha a senha deles.", c.name), Manage::DeleteCompany { id: c.id.clone() }));
                    }
                    if theme::icon_button(ui, Icon::Refresh, t!("Trocar o código de convite (o antigo deixa de valer para computadores novos)"), true).clicked() {
                        self.clients.confirm = Some((t!("Trocar o código de convite de {}? O código antigo deixa de valer para instalações novas; os computadores já ligados continuam.", c.name), Manage::NewKey { id: c.id.clone() }));
                    }
                    if theme::icon_button(ui, Icon::Edit, t!("Renomear"), true).clicked() {
                        self.clients.rename = Some((c.id.clone(), c.name.clone()));
                    }
                    if theme::primary(ui, Some(Icon::Link), t!("Convidar computador"), None).on_hover_text(t!("Código para instalar o Elo Cliente num computador desta empresa")).clicked() {
                        self.clients.invite = Some((c.id.clone(), 0));
                    }
                });
            });
            ui.add_space(8.0);
        }
        let q = self.clients.search.trim().to_lowercase();
        let list: Vec<&DeviceEntry> = o
            .devices
            .iter()
            .filter(|d| match sel.as_deref() {
                None => true,
                Some("") => d.company.is_none(),
                Some(c) => d.company.as_deref() == Some(c),
            })
            .filter(|d| { q.is_empty() || [&d.name, &d.alias, &d.notes, &d.id].iter().any(|t| t.to_lowercase().contains(&q)) || pretty_id(&d.id).contains(&q)})
            .collect();
        if o.companies.is_empty() {
            card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(t!("Nenhuma empresa ainda")).font(theme::semibold(14.0)).color(p.text));
                ui.add(egui::Label::new(RichText::new(t!("Crie uma empresa (\"Nova empresa\"), clique em \"Convidar computador\" e mande o código para o cliente. Ele instala o Elo Cliente, cola o código e o computador aparece aqui. O Elo Cliente só recebe conexões, sempre com aceite na tela, e tem o botão \"Pedir ajuda\".")).size(12.5).color(p.text2)).wrap());
            });
            ui.add_space(10.0);
        }
        if list.is_empty() {
            ui.label(RichText::new(if q.is_empty() { t!("Nenhum computador aqui ainda.") } else { t!("Nada encontrado.") }).size(12.5).color(p.muted));
            return;
        }
        let mut connect = None;
        let mut edit = None;
        for d in list {
            let company = d.company.as_ref().and_then(|c| o.companies.iter().find(|x| x.id == *c)).map(|c| c.name.clone());
            card(p).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 16.0, os_color(&d.os));
                    icons::paint(ui.painter(), r.shrink(8.0), Icon::Monitor, Color32::WHITE);
                    let dot = r.right_bottom() - Vec2::splat(3.0);
                    ui.painter().circle_filled(dot, 5.5, p.surface);
                    ui.painter().circle_filled(dot, 4.0, if d.online { p.success } else { p.muted });
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        let title = if d.alias.is_empty() { d.name.clone() } else { d.alias.clone() };
                        ui.label(RichText::new(title).font(theme::semibold(13.0)).color(p.text));
                        let mut sub = vec![pretty_id(&d.id)];
                        if !d.alias.is_empty() && !d.name.is_empty() {
                            sub.push(d.name.clone());
                        }
                        if !d.os.is_empty() {
                            sub.push(d.os.clone());
                        }
                        if sel.is_none()
                            && let Some(c) = &company
                        {
                            sub.push(c.clone());
                        }
                        sub.push(if d.online { t!("online").into() } else if d.last_seen > 0 { t!("visto {}", ago(d.last_seen)) } else { t!("offline").into() });
                        ui.label(RichText::new(sub.join(" · ")).size(11.5).color(p.text2));
                        if !d.notes.is_empty() {
                            ui.add(egui::Label::new(RichText::new(&d.notes).size(11.5).color(p.muted)).truncate());
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if theme::icon_button(ui, Icon::Edit, t!("Nome, empresa e observações"), true).clicked() {
                            edit = Some(d.clone());
                        }
                        if ui.add_enabled(d.online, egui::Button::new(t!("Conectar"))).on_hover_text(t!("Pede acesso (o cliente aceita na tela)")).on_disabled_hover_text(t!("Offline")).clicked() {
                            connect = Some(d.id.clone());
                        }
                    });
                });
            });
            ui.add_space(6.0);
        }
        if let Some(id) = connect {
            self.connect(id, String::new());
        }
        if let Some(d) = edit {
            self.clients.edit = Some(DeviceEdit { id: d.id, alias: d.alias, notes: d.notes, company: d.company });
        }
    }

    /// Janelas da aba Clientes.
    pub fn clients_dialogs(&mut self, ctx: &egui::Context) {
        let Some(o) = self.overview.clone() else { return ; };
        let p = if self.settings.dark { theme::DARK } else { theme::LIGHT };
        let frame = egui::Frame::new().fill(p.raised).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(22));
        // Código de suporte: o técnico passa o código dele e a pessoa digita
        // no aparelho (o pedido vem só para ele, que entra sem aceite). Para
        // o Elo Cliente antigo, dá para digitar o código da tela da pessoa.
        if self.support_input.is_some() {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let tech_feature = self.features.iter().any(|f| f == elo_proto::ctrl::FEATURE_TECH_CODE);
            let screen_feature = self.features.iter().any(|f| f == elo_proto::ctrl::FEATURE_SUPPORT_CODE);
            let mine = self.tech_code.clone().filter(|(_, exp)| *exp > now);
            let (mut ok, mut close, mut again) = (false, false, false);
            let code = self.support_input.as_mut().expect("aberta");
            egui::Modal::new(egui::Id::unique("codigo-suporte")).frame(frame).show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(RichText::new(t!("Código de suporte")).font(theme::semibold(16.0)).color(p.text));
                if tech_feature {
                    ui.add(egui::Label::new(RichText::new(t!("Passe este código para a pessoa digitar no aparelho (\"Solicitar suporte\"). O pedido vem só para você e o Elo conecta sozinho, sem ela precisar aceitar.")).size(12.0).color(p.text2)).wrap());
                    ui.add_space(10.0);
                    egui::Frame::new().fill(theme::alpha(p.accent, 0.08)).stroke(Stroke::new(1.0, theme::alpha(p.accent, 0.35))).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.vertical_centered(|ui| match &mine {
                            Some((c, exp)) => {
                                let pretty = if c.len() == 6 { format!("{} {}", &c[..3], &c[3..]) } else { c.clone() };
                                ui.label(RichText::new(pretty).font(theme::mono(34.0)).color(p.text));
                                ui.label(RichText::new(t!("Vale uma vez, por mais {} min. Deixe esta janela aberta.", exp.saturating_sub(now).div_ceil(60))).size(11.5).color(p.muted));
                            }
                            None if self.tech_code.is_some() => {
                                ui.label(RichText::new(t!("O código venceu.")).size(13.0).color(p.text2));
                            }
                            None => {
                                ui.spinner();
                            }
                        });
                    });
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(20));
                }
                if screen_feature {
                    ui.add_space(12.0);
                    let hint = if tech_feature { t!("Ou, se a tela da pessoa mostra um código (Elo Cliente antigo), digite-o aqui:") } else { t!("A pessoa toca em \"Solicitar suporte\" (ou \"Pedir ajuda\") e lê o código da tela. Com ele você entra direto, sem ela precisar aceitar.") };
                    ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(p.text2)).wrap());
                    ui.add_space(6.0);
                    let r = ui.add(egui::TextEdit::singleline(code).font(theme::mono(20.0)).hint_text("000 000").char_limit(9).desired_width(f32::INFINITY));
                    if !tech_feature {
                        r.request_focus();
                    }
                }
                let digits = code.chars().filter(|c| c.is_ascii_digit()).count();
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if screen_feature {
                        ok = ui.add_enabled_ui(digits == 6, |ui| theme::primary(ui, None, t!("Entrar"), None)).inner.clicked() || (digits == 6 && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    }
                    close = theme::secondary(ui, None, t!("Fechar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    if tech_feature && theme::secondary(ui, Some(Icon::Refresh), t!("Gerar outro")).clicked() {
                        again = true;
                    }
                });
            });
            if ok {
                let c: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
                let _ = self.control.tx.send(Command::FindSupport(c));
                self.support_input = None;
            } else if close {
                self.support_input = None;
                self.tech_code = None;
            } else if again {
                self.tech_code = None;
                let _ = self.control.tx.send(Command::TechCode);
            }
        }
        // Empresa nova.
        if let Some(name) = self.clients.new_company.as_mut() {
            let (mut ok, mut close) = (false, false);
            egui::Modal::new(egui::Id::unique("nova-empresa")).frame(frame).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new(t!("Nova empresa")).font(theme::semibold(16.0)).color(p.text));
                ui.add_space(8.0);
                let r = ui.add(egui::TextEdit::singleline(name).hint_text(t!("Nome da empresa cliente")).desired_width(f32::INFINITY));
                r.request_focus();
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = theme::primary(ui, None, t!("Criar"), None).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                    close = theme::secondary(ui, None, t!("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            if ok && !name.trim().is_empty() {
                let n = name.trim().to_string();
                self.manage(Manage::CreateCompany { name: n });
                self.clients.new_company = None;
            } else if close {
                self.clients.new_company = None;
            }
        }
        // Renomear empresa.
        if let Some((id, name)) = self.clients.rename.as_mut() {
            let (mut ok, mut close) = (false, false);
            egui::Modal::new(egui::Id::unique("renomear-empresa")).frame(frame).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new(t!("Renomear empresa")).font(theme::semibold(16.0)).color(p.text));
                ui.add_space(8.0);
                ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = theme::primary(ui, None, t!("Salvar"), None).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                    close = theme::secondary(ui, None, t!("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            if ok {
                let m = Manage::RenameCompany { id: id.clone(), name: name.trim().to_string() };
                self.manage(m);
                self.clients.rename = None;
            } else if close {
                self.clients.rename = None;
            }
        }
        // Convite.
        if let Some((cid, choice)) = self.clients.invite.clone() {
            let targets = self.invite_targets();
            let company = o.companies.iter().find(|c| c.id == cid).cloned();
            let mut close = company.is_none();
            let mut pick = choice;
            egui::Modal::new(egui::Id::unique("convite")).frame(frame).show(ctx, |ui| {
                ui.set_width(520.0);
                let Some(c) = &company else { return };
                ui.label(RichText::new(t!("Convidar um computador de {}", c.name)).font(theme::semibold(16.0)).color(p.text));
                ui.add_space(6.0);
                if targets.is_empty() {
                    ui.add(egui::Label::new(RichText::new(t!("Configure como os clientes chegam a este servidor: em Configurações → Servidor, preencha o endereço público (wss://…) ou ligue as conexões da rede.")).size(12.5).color(p.warning)).wrap());
                } else {
                    if targets.len() > 1 {
                        theme::field_label(ui, t!("Os clientes chegam ao servidor"));
                        for (i, (label, _)) in targets.iter().enumerate() {
                            ui.radio_value(&mut pick, i, label.as_str());
                        }
                    } else {
                        ui.label(RichText::new(t!("Servidor: {}", targets[0].0)).size(12.0).color(p.text2));
                    }
                    let t = &targets[pick.min(targets.len() - 1)].1;
                    // A chave dos técnicos vai no convite só de quem a tem aqui:
                    // vinda do servidor, ela não protegeria nada.
                    let ca = match self.settings.ca_secret().map(|k| elo_proto::cert::to_hex(&elo_proto::cert::public_of(&k))) {
                        Some(mine) if mine == o.ca => mine,
                        _ if o.ca.is_empty() => String::new(),
                        _ => {
                            ui.add_space(8.0);
                            ui.add(egui::Label::new(RichText::new(t!("Só quem tem a chave dos técnicos gera convites. Peça a um administrador que tenha a chave neste computador, ou importe-a em Clientes → Técnicos.")).size(12.5).color(p.warning)).wrap());
                            return;
                        }
                    };
                    if ca.is_empty() {
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(RichText::new(t!("Ainda não há chave dos técnicos: crie em Clientes → Técnicos. Com ela, só técnicos aprovados acessam os computadores dos clientes, e nem quem controla o servidor consegue se passar por técnico.")).size(11.5).color(p.warning)).wrap());
                    }
                    let code = Invite { address: t.address.clone(), tls: t.tls, pin: t.pin.clone(), company: c.id.clone(), key: c.key.clone(), name: c.name.clone(), ca }.encode();
                    ui.add_space(8.0);
                    theme::field_label(ui, t!("Código de convite"));
                    egui::Frame::new().fill(p.sunken).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(&code).font(theme::mono(11.5)).color(p.text)).wrap());
                    });
                    ui.add_space(8.0);
                    let message = format!(
                        "Para receber suporte neste computador:\n1. Baixe e instale o Elo Cliente: {DOWNLOAD}\n2. Abra e cole este código de convite:\n{code}\n\nNinguém acessa o computador sem você aceitar na tela. Quando precisar, use o botão \"Pedir ajuda\"."
                    );
                    ui.horizontal(|ui| {
                        if theme::primary(ui, Some(Icon::Copy), t!("Copiar mensagem para o cliente"), None).clicked() {
                            copy(ui, &message);
                            self.toast(t!("Mensagem com o link e o código copiada."));
                        }
                        if theme::secondary(ui, Some(Icon::Copy), t!("Copiar só o código")).clicked() {
                            copy(ui, &code);
                            self.toast(t!("Código de convite copiado."));
                        }
                    });
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(t!("Para instalar em muitas máquinas, a TI pode salvar o código num arquivo convite.txt: em C:\\ProgramData\\Elo\\ (Windows), /etc/elo/ (Linux) ou /Library/Application Support/Elo/ (Mac). O Elo Cliente lê sozinho na primeira abertura.")).size(11.5).color(p.muted)).wrap());
                }
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = theme::secondary(ui, None, t!("Fechar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            self.clients.invite = if close { None } else { Some((cid, pick)) };
        }
        // Editar computador.
        if let Some(e) = self.clients.edit.as_mut() {
            let (mut ok, mut close, mut forget) = (false, false, false);
            egui::Modal::new(egui::Id::unique("editar-computador")).frame(frame).show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(RichText::new(t!("Computador {}", pretty_id(&e.id))).font(theme::semibold(16.0)).color(p.text));
                ui.add_space(8.0);
                theme::field_label(ui, t!("Nome (como aparece para os técnicos)"));
                ui.add(egui::TextEdit::singleline(&mut e.alias).hint_text(t!("vazio = o nome que o computador informa")).desired_width(f32::INFINITY));
                theme::field_label(ui, t!("Empresa"));
                let current = e.company.as_ref().and_then(|c| o.companies.iter().find(|x| x.id == *c)).map(|c| c.name.clone()).unwrap_or_else(|| t!("Sem empresa").into());
                egui::ComboBox::from_id_salt("empresa-computador").selected_text(current).width(ui.available_width()).show_ui(ui, |ui| {
                    ui.selectable_value(&mut e.company, None, t!("Sem empresa"));
                    for c in &o.companies {
                        ui.selectable_value(&mut e.company, Some(c.id.clone()), &c.name);
                    }
                });
                theme::field_label(ui, t!("Observações"));
                ui.add(egui::TextEdit::multiline(&mut e.notes).desired_rows(4).hint_text(t!("setor, usuário, impressora, senha do Wi-Fi não!…")).desired_width(f32::INFINITY));
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = theme::primary(ui, None, t!("Salvar"), None).clicked();
                    close = theme::secondary(ui, None, t!("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        forget = theme::danger_subtle(ui, None, t!("Tirar da lista")).on_hover_text(t!("Some do painel; se o Elo dele abrir de novo, volta sem empresa")).clicked();
                    });
                });
            });
            if ok {
                let m = Manage::SetDevice { id: e.id.clone(), company: e.company.clone(), alias: e.alias.clone(), notes: e.notes.clone() };
                self.manage(m);
                self.clients.edit = None;
            } else if forget {
                let id = e.id.clone();
                self.clients.edit = None;
                self.clients.confirm = Some((t!("Tirar o computador {} da lista?", pretty_id(&id)), Manage::ForgetDevice { id }));
            } else if close {
                self.clients.edit = None;
            }
        }
        // Técnicos (administradores).
        if self.clients.techs_open {
            let mut close = false;
            let mut create = false;
            let mut remove = None;
            let mut make_ca = false;
            let mut import = false;
            let mut export = false;
            let mut approve = None;
            let org = self.org.clone();
            let (mut edit_org, mut new_code, mut copy_code) = (false, false, false);
            let mut approve_req: Option<(String, String, String)> = None;
            let mut reject_req: Option<(String, String)> = None;
            let holder = self.settings.ca_secret().map(|k| elo_proto::cert::to_hex(&elo_proto::cert::public_of(&k)));
            let has_ca = !o.ca.is_empty() && holder.as_deref() == Some(o.ca.as_str());
            let ca_import = &mut self.ca_import;
            egui::Modal::new(egui::Id::unique("tecnicos")).frame(frame).show(ctx, |ui| {
                ui.set_width(520.0);
                ui.label(RichText::new(t!("Técnicos")).font(theme::semibold(16.0)).color(p.text));
                ui.label(RichText::new(t!("Cada técnico entra no Elo com usuário e senha (Configurações → Conta de técnico) e vê todas as empresas.")).size(12.0).color(p.text2));
                ui.add_space(8.0);
                // Chave dos técnicos.
                egui::Frame::new().fill(p.sunken).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(t!("Chave dos técnicos")).font(theme::semibold(13.0)).color(p.text));
                    if o.ca.is_empty() {
                        ui.add(egui::Label::new(RichText::new(t!("Com ela, os computadores dos clientes só aceitam técnicos que você aprovou, e nem quem controla o servidor consegue se passar por técnico. A chave fica neste computador: guarde uma cópia.")).size(11.5).color(p.text2)).wrap());
                        ui.add_space(4.0);
                        make_ca = theme::primary(ui, Some(Icon::Shield), t!("Criar chave dos técnicos"), None).clicked();
                    } else if has_ca {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(fp(&o.ca)).font(theme::mono(11.5)).color(p.text));
                            ui.label(RichText::new(t!("· neste computador")).size(11.5).color(p.success));
                        });
                        export = ui.small_button(t!("Copiar a chave para outro administrador")).on_hover_text(t!("Quem tiver este texto aprova técnicos. Passe só por um meio seguro e apague depois.")).clicked();
                    } else {
                        ui.label(RichText::new(fp(&o.ca)).font(theme::mono(11.5)).color(p.text));
                        ui.add(egui::Label::new(RichText::new(if holder.is_some() { t!("A chave guardada neste computador não é a do servidor. Importe a certa ou peça a quem a tem para aprovar.") } else { t!("A chave está no computador de quem a criou. Para aprovar técnicos e gerar convites aqui, cole a chave copiada de lá.") }).size(11.5).color(p.warning)).wrap());
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(ca_import).password(true).hint_text(CA_PREFIX).desired_width(300.0));
                            import = ui.add_enabled(!ca_import.trim().is_empty(), egui::Button::new(t!("Importar"))).clicked();
                        });
                        if ui.small_button(t!("Criar outra chave…")).clicked() {
                            make_ca = true;
                        }
                    }
                });
                ui.add_space(8.0);
                // Organização: servidor fechado, código de acesso e login pela conta dela.
                if let Some(org) = &org {
                    egui::Frame::new().fill(p.sunken).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if org.name.is_empty() { t!("Organização").to_string() } else { t!("Organização {}", org.name) }).font(theme::semibold(13.0)).color(p.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                edit_org = ui.small_button(t!("Configurar…")).clicked();
                            });
                        });
                        let state = if org.private { t!("Servidor fechado: só conecta quem tem o código de acesso, um convite de empresa ou uma conta da organização.") } else { t!("Servidor aberto: qualquer um com o endereço conecta (mas só os técnicos acessam os computadores das empresas).") };
                        ui.add(egui::Label::new(RichText::new(state).size(11.5).color(if org.private { p.success } else { p.text2 })).wrap());
                        if !org.code.is_empty() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(t!("Código de acesso:")).size(11.5).color(p.text2));
                                ui.label(RichText::new(&org.code).font(theme::mono(12.0)).color(p.text));
                                copy_code = ui.small_button(t!("Copiar instruções")).on_hover_text(t!("Endereço do servidor e código, para mandar a quem vai entrar")).clicked();
                                new_code = ui.small_button(t!("Trocar")).clicked();
                            });
                        }
                        if org.sso.enabled() {
                            let mut how = vec![t!("Login pela conta da organização: {}", org.sso.issuer)];
                            if org.sso.only_sso {
                                how.push(t!("só por ele").into());
                            }
                            if org.sso.auto_approve {
                                how.push(t!("entrada automática").into());
                            }
                            ui.add(egui::Label::new(RichText::new(how.join(" · ")).size(11.5).color(p.text2)).wrap());
                        }
                    });
                    if !org.requests.is_empty() {
                        ui.add_space(8.0);
                        ui.label(RichText::new(t!("Pedidos para participar ({})", org.requests.len())).font(theme::semibold(13.0)).color(p.text));
                        for r in &org.requests {
                            egui::Frame::new().fill(theme::alpha(p.warning, 0.10)).stroke(Stroke::new(1.0, theme::alpha(p.warning, 0.45))).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    // Nome à esquerda (cortado se for longo), botões à direita;
                                    // os detalhes vão na linha de baixo, com a largura toda.
                                    let w = (ui.available_width() - 190.0).max(80.0);
                                    ui.scope(|ui| {
                                        ui.set_max_width(w);
                                        ui.add(egui::Label::new(RichText::new(&r.name).font(theme::semibold(12.5)).color(p.text)).truncate());
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button(t!("Recusar")).clicked() {
                                            reject_req = Some((r.user.clone(), r.name.clone()));
                                        }
                                        if theme::primary(ui, Some(Icon::Check), t!("Aprovar"), None).clicked() {
                                            approve_req = Some((r.user.clone(), r.name.clone(), r.key.clone()));
                                        }
                                    });
                                });
                                let phone = if r.phone.is_empty() { String::new() } else { format!(" · {}", r.phone) };
                                ui.add(egui::Label::new(RichText::new(format!("{}{}", r.email, phone)).size(12.0).color(p.text)).wrap());
                                let via = if r.sso { t!("pela conta da organização") } else { t!("com e-mail e senha") };
                                let key = if r.key.is_empty() { String::new() } else { t!(" · chave {}", fp(&r.key)) };
                                ui.add(egui::Label::new(RichText::new(t!("{} · de {} · {}{}", via, r.ip, ago(r.since), key)).size(11.0).color(p.text2)).wrap());
                            });
                            ui.add_space(4.0);
                        }
                    }
                    ui.add_space(8.0);
                }
                for t in &o.techs {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} ({}){}", t.name, t.user, if t.admin { t!(" · administrador") } else { "" })).size(12.5).color(p.text));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if t.user != o.me.user && ui.small_button(t!("Remover")).clicked() {
                                remove = Some(t.user.clone());
                            }
                        });
                    });
                    // Contato e como entrou (ficam nos registros da organização).
                    if let Some(m) = org.as_ref().and_then(|g| g.members.iter().find(|m| m.user == t.user)) {
                        let mut info = Vec::new();
                        if !m.email.is_empty() && m.email != t.user {
                            info.push(m.email.clone());
                        }
                        if !m.phone.is_empty() {
                            info.push(m.phone.clone());
                        }
                        if m.sso {
                            info.push(t!("conta da organização").into());
                        }
                        if !m.approved_by.is_empty() {
                            info.push(t!("aprovado por {}", m.approved_by));
                        }
                        if !info.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(14.0);
                                ui.label(RichText::new(info.join(" · ")).size(11.0).color(p.muted));
                            });
                        }
                    }
                    if !o.ca.is_empty() {
                        for k in &t.keys {
                            let (ok, status) = key_status(k, &o.ca);
                            ui.horizontal(|ui| {
                                ui.add_space(14.0);
                                ui.label(RichText::new(fp(&k.key)).font(theme::mono(11.0)).color(p.text2));
                                ui.label(RichText::new(status).size(11.0).color(if ok { p.success } else { p.warning }));
                                if !ok && has_ca && ui.small_button(t!("Aprovar…")).clicked() {
                                    approve = Some((t.user.clone(), t.name.clone(), k.key.clone()));
                                }
                            });
                        }
                    }
                }
                ui.separator();
                ui.label(RichText::new(t!("Novo técnico")).font(theme::semibold(13.0)).color(p.text));
                let n = &mut self.clients.new_tech;
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut n.user).hint_text(t!("usuário")).desired_width(130.0));
                    ui.add(egui::TextEdit::singleline(&mut n.name).hint_text("nome").desired_width(150.0));
                    ui.add(egui::TextEdit::singleline(&mut n.password).password(true).hint_text(t!("senha (8+)")).desired_width(ui.available_width()));
                });
                ui.checkbox(&mut n.admin, t!("Administrador (cria e remove técnicos)"));
                let ready = !n.user.trim().is_empty() && n.password.chars().count() >= 8;
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    create = ui.add_enabled(ready, egui::Button::new(t!("Criar técnico"))).clicked();
                    close = theme::secondary(ui, None, t!("Fechar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            if create {
                let n = std::mem::take(&mut self.clients.new_tech);
                self.manage(Manage::CreateTech { user: n.user, name: n.name, password: n.password, admin: n.admin });
            }
            if make_ca {
                if o.ca.is_empty() {
                    self.create_ca();
                } else {
                    self.clients.new_ca = true;
                }
            }
            if export && let Some(k) = self.settings.ca_secret() {
                ctx.copy_text(format!("{CA_PREFIX}{}", elo_proto::cert::to_hex(&k)));
                self.toast(t!("Chave dos técnicos copiada. Cole no Elo do outro administrador e apague a cópia."));
            }
            if import {
                let text = std::mem::take(&mut self.ca_import);
                match elo_proto::cert::key_from_hex(text.trim().trim_start_matches(CA_PREFIX)) {
                    Some(k) if elo_proto::cert::to_hex(&elo_proto::cert::public_of(&k)) == o.ca => {
                        self.settings.tech_ca_secret = elo_proto::cert::to_hex(&k);
                        self.settings.save();
                        self.toast(t!("Chave dos técnicos importada: este computador já aprova técnicos e gera convites."));
                        self.auto_certify();
                    }
                    _ => self.error(t!("Essa não é a chave dos técnicos deste servidor.")),
                }
            }
            if approve.is_some() {
                self.clients.approve = approve;
            }
            if edit_org && let Some(g) = &org {
                self.clients.org_edit = Some(OrgEdit { name: g.name.clone(), private: g.private, sso: g.sso.clone(), domains: g.sso.domains.join(", ") });
            }
            if new_code {
                self.clients.confirm = Some((t!("Trocar o código de acesso? O atual deixa de valer para computadores novos; os que já entraram continuam.").to_string(), Manage::NewOrgCode));
            }
            if copy_code && let Some(g) = &org {
                let addr = self.invite_targets().first().map(|t| t.1.address.clone()).unwrap_or_default();
                let who = if g.name.is_empty() { String::new() } else { format!(" ({})", g.name) };
                let text = format!("Para entrar no servidor do Elo da organização{who}:\n1. Baixe o Elo: {DOWNLOAD}\n2. Em Configurações → Servidor, desligue \"Rodar o servidor neste computador\" e use o endereço: {addr}\n3. Código de acesso: {}\n4. Em Configurações → Conta de técnico, entre pela conta da organização ou peça para participar.", g.code);
                ctx.copy_text(text);
                self.toast(t!("Instruções com o endereço e o código copiadas. Mande só para quem deve entrar."));
            }
            if let Some((user, name)) = reject_req {
                self.clients.confirm = Some((t!("Recusar o pedido de {}?", name), Manage::Reject { user }));
            }
            if let Some((user, name, key)) = approve_req {
                if has_ca && !key.is_empty() {
                    // Com a chave dos técnicos: confere o código da chave da pessoa.
                    self.clients.approve_member = Some((user, name, key));
                } else {
                    self.manage(Manage::Approve { user, admin: false });
                    self.toast(t!("Entrada de {} aprovada.", name));
                }
            }
            if let Some(user) = remove {
                self.clients.confirm = Some((t!("Remover o técnico {}? Ele sai na hora de todos os apps.", user), Manage::DeleteTech { user }));
            }
            if close {
                self.clients.techs_open = false;
            }
        }
        // Aprovar a chave de um técnico.
        if let Some((user, name, key)) = self.clients.approve.clone() {
            let (mut ok, mut close) = (false, false);
            egui::Modal::new(egui::Id::unique("aprovar-tecnico")).frame(frame).show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(RichText::new(t!("Aprovar {}", name)).font(theme::semibold(16.0)).color(p.text));
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(t!("Peça a {} para abrir Configurações → Conta de técnico no Elo e ler o código da chave. Aprove só se for igual a este:", name)).size(12.5).color(p.text2)).wrap());
                ui.add_space(6.0);
                ui.label(RichText::new(fp(&key)).font(theme::mono(16.0)).color(p.text));
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(t!("Se o código for diferente, alguém trocou a chave no caminho: não aprove.")).size(11.5).color(p.warning)).wrap());
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = theme::primary(ui, Some(Icon::Check), t!("O código confere: aprovar"), None).clicked();
                    close = theme::secondary(ui, None, t!("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            if ok {
                self.certify(&user, &name, &key);
                self.clients.approve = None;
            } else if close {
                self.clients.approve = None;
            }
        }
        // Aprovar um pedido de entrada conferindo a chave do computador da pessoa.
        if let Some((user, name, key)) = self.clients.approve_member.clone() {
            let (mut both, mut only, mut close) = (false, false, false);
            egui::Modal::new(egui::Id::unique("aprovar-pedido")).frame(frame).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(t!("Aprovar a entrada de {}", name)).font(theme::semibold(16.0)).color(p.text));
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(t!("Para que {} já acesse os computadores das empresas, aprove também a chave do computador dela: peça o código que aparece em Configurações → Conta de técnico e confira com este:", name)).size(12.5).color(p.text2)).wrap());
                ui.add_space(6.0);
                ui.label(RichText::new(fp(&key)).font(theme::mono(16.0)).color(p.text));
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(t!("Se o código for diferente, alguém trocou a chave no caminho: aprove só a pessoa e não a chave.")).size(11.5).color(p.warning)).wrap());
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    both = theme::primary(ui, Some(Icon::Check), t!("O código confere: aprovar"), None).clicked();
                    only = theme::secondary(ui, None, t!("Aprovar só a pessoa")).clicked();
                    close = theme::secondary(ui, None, t!("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            if both || only {
                self.manage(Manage::Approve { user: user.clone(), admin: false });
                if both {
                    self.certify(&user, &name, &key);
                }
                self.toast(t!("Entrada de {} aprovada.", name));
            }
            if both || only || close {
                self.clients.approve_member = None;
            }
        }
        // Configuração da organização.
        if let Some(e) = self.clients.org_edit.as_mut() {
            let (mut ok, mut close) = (false, false);
            egui::Modal::new(egui::Id::unique("organizacao")).frame(frame).show(ctx, |ui| {
                ui.set_width(540.0);
                // Quando rola, ocupa a altura toda da janela (senão fica baixinho e esconde os botões).
                let max_h = (ctx.content_rect().height() - 120.0).max(240.0);
                egui::ScrollArea::vertical().max_height(max_h).min_scrolled_height(max_h).show(ui, |ui| {
                    ui.label(RichText::new(t!("Organização")).font(theme::semibold(16.0)).color(p.text));
                    ui.add_space(6.0);
                    theme::field_label(ui, t!("Nome"));
                    ui.add(egui::TextEdit::singleline(&mut e.name).hint_text(t!("como aparece para quem entra (ex.: Suporte da Empresa)")).desired_width(f32::INFINITY));
                    ui.add_space(4.0);
                    ui.checkbox(&mut e.private, t!("Servidor fechado: só conecta quem tem o código de acesso"));
                    if e.private {
                        ui.add(egui::Label::new(RichText::new(t!("Também entram os computadores com convite de empresa e quem tem conta na organização. Ao fechar, os computadores que já usavam o servidor continuam: tire da lista (Clientes) os que você não reconhecer.")).size(11.5).color(p.muted)).wrap());
                    }
                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(RichText::new(t!("Login pela conta da organização (OpenID Connect)")).font(theme::semibold(13.0)).color(p.text));
                    ui.add(egui::Label::new(RichText::new(t!("Google Workspace, Microsoft 365 (Entra ID), Keycloak, Okta e outros. No provedor, crie um app do tipo \"aplicativo para computador\" (instalado), com retorno em http://127.0.0.1 (qualquer porta). A senha e a verificação em duas etapas ficam com o provedor.")).size(11.5).color(p.muted)).wrap());
                    ui.horizontal(|ui| {
                        if ui.small_button("Google").clicked() {
                            e.sso.issuer = "https://accounts.google.com".into();
                        }
                        if ui.small_button("Microsoft").clicked() {
                            e.sso.issuer = "https://login.microsoftonline.com/ID-DO-LOCATARIO/v2.0".into();
                        }
                    });
                    theme::field_label(ui, t!("Emissor (issuer)"));
                    ui.add(egui::TextEdit::singleline(&mut e.sso.issuer).font(theme::mono(11.5)).hint_text("https://…").desired_width(f32::INFINITY));
                    theme::field_label(ui, t!("ID do cliente"));
                    ui.add(egui::TextEdit::singleline(&mut e.sso.client_id).font(theme::mono(11.5)).desired_width(f32::INFINITY));
                    theme::field_label(ui, t!("Segredo do cliente (só se o provedor exigir, como o Google)"));
                    ui.add(egui::TextEdit::singleline(&mut e.sso.client_secret).font(theme::mono(11.5)).password(true).desired_width(f32::INFINITY));
                    theme::field_label(ui, t!("Domínios de e-mail aceitos"));
                    ui.add(egui::TextEdit::singleline(&mut e.domains).hint_text(t!("empresa.com.br, filial.com.br (vazio = qualquer conta do provedor)")).desired_width(f32::INFINITY));
                    theme::field_label(ui, t!("Texto do botão"));
                    ui.add(egui::TextEdit::singleline(&mut e.sso.label).hint_text(t!("Entrar com a conta da organização")).desired_width(f32::INFINITY));
                    let no_domain = e.domains.split(',').all(|d| d.trim().is_empty());
                    ui.add_enabled_ui(!no_domain, |ui| {
                        ui.checkbox(&mut e.sso.auto_approve, t!("Quem é de um domínio aceito já entra, sem esperar aprovação"));
                    });
                    if no_domain {
                        e.sso.auto_approve = false;
                        if !e.sso.issuer.trim().is_empty() {
                            ui.add(egui::Label::new(RichText::new(t!("Sem domínio, qualquer conta do provedor pode pedir para entrar (no Google, qualquer Gmail). Os pedidos continuam passando por você.")).size(11.5).color(p.warning)).wrap());
                        }
                    }
                    ui.checkbox(&mut e.sso.only_sso, t!("Técnicos só entram pela conta da organização (administradores mantêm a senha, para emergências)"));
                    ui.label(RichText::new(t!("Deixe o emissor vazio para desligar o login pela conta da organização.")).size(11.5).color(p.muted));
                });
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = theme::primary(ui, None, t!("Salvar"), None).clicked();
                    close = theme::secondary(ui, None, t!("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            if ok {
                let mut sso = e.sso.clone();
                sso.domains = e.domains.split(',').map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect();
                let (name, private) = (e.name.trim().to_string(), e.private);
                let old = self.org.as_ref().map(|o| o.sso.clone()).unwrap_or_default();
                self.manage(Manage::SetOrg { name, private });
                if sso != old {
                    self.manage(Manage::SetSso(sso));
                }
                self.clients.org_edit = None;
                self.toast(t!("Organização salva."));
            } else if close {
                self.clients.org_edit = None;
            }
        }
        // Trocar a chave dos técnicos.
        if self.clients.new_ca {
            let (mut ok, mut close) = (false, false);
            egui::Modal::new(egui::Id::unique("nova-chave-tecnicos")).frame(frame).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.add(egui::Label::new(RichText::new(t!("Criar outra chave dos técnicos? Todas as aprovações deixam de valer, e os computadores dos clientes só voltam a aceitar técnicos depois de receber um convite novo.")).size(13.5).color(p.text)).wrap());
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = theme::danger_button(ui, t!("Criar outra")).clicked();
                    close = theme::secondary(ui, None, t!("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            if ok {
                self.create_ca();
            }
            if ok || close {
                self.clients.new_ca = false;
            }
        }
        // Confirmação.
        if let Some((text, action)) = self.clients.confirm.clone() {
            let (mut ok, mut close) = (false, false);
            egui::Modal::new(egui::Id::unique("confirmar-empresa")).frame(frame).show(ctx, |ui| {
                ui.set_width(400.0);
                ui.add(egui::Label::new(RichText::new(text).size(13.5).color(p.text)).wrap());
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ok = theme::danger_button(ui, t!("Confirmar")).clicked();
                    close = theme::secondary(ui, None, t!("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                });
            });
            if ok {
                if matches!(action, Manage::DeleteCompany { .. }) {
                    self.clients.company = None;
                }
                self.manage(action);
                self.clients.confirm = None;
            } else if close {
                self.clients.confirm = None;
            }
        }
    }

    /// Servidor fechado da organização pediu o código de acesso.
    pub fn access_dialog(&mut self, ctx: &egui::Context) {
        let Some((org, wrong)) = self.access_prompt.clone() else { return };
        let p = if self.settings.dark { theme::DARK } else { theme::LIGHT };
        let frame = egui::Frame::new().fill(p.raised).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(22));
        let (mut ok, mut close) = (false, false);
        egui::Modal::new(egui::Id::unique("codigo-acesso")).frame(frame).show(ctx, |ui| {
            ui.set_width(440.0);
            let title = if org.is_empty() { t!("Servidor fechado").to_string() } else { t!("Servidor da organização {}", org) };
            ui.label(RichText::new(title).font(theme::semibold(16.0)).color(p.text));
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(t!("Este servidor só aceita computadores com o código de acesso da organização. Peça o código ao administrador dela.")).size(12.5).color(p.text2)).wrap());
            if wrong {
                ui.add(egui::Label::new(RichText::new(t!("O código informado não vale (pode ter sido trocado).")).size(12.0).color(p.danger)).wrap());
            }
            ui.add_space(8.0);
            let r = ui.add(egui::TextEdit::singleline(&mut self.access_input).font(theme::mono(14.0)).hint_text("abcd-efgh-jkmn-pqrs").desired_width(f32::INFINITY));
            r.request_focus();
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = elo_proto::ctrl::clean_code(&self.access_input).len() >= 8;
                ok = ui.add_enabled(ready, egui::Button::new(t!("Conectar"))).clicked() || (ready && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                close = theme::secondary(ui, None, t!("Agora não")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if ok {
            self.settings.access = self.access_input.trim().to_string();
            self.settings.save();
            self.access_prompt = None;
            self.send_identity();
        } else if close {
            self.access_prompt = None;
        }
    }

    /// Cria a chave dos técnicos neste computador e manda a parte pública.
    fn create_ca(&mut self) {
        let k = elo_proto::cert::new_secret();
        self.settings.tech_ca_secret = elo_proto::cert::to_hex(&k);
        self.settings.save();
        self.certified.clear();
        self.manage(Manage::SetCa { public: elo_proto::cert::to_hex(&elo_proto::cert::public_of(&k)) });
        self.toast(t!("Chave dos técnicos criada. Ela fica neste computador: use \"Copiar a chave\" para guardar uma cópia ou levar a outro administrador."));
    }

    // ── Elo Cliente ───────────────────────────────────────────────────

    pub fn client_home(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let w = ui.available_width().min(560.0);
            ui.vertical_centered(|ui| {
                ui.set_max_width(w);
                ui.add_space(12.0);
                let Some(company) = self.settings.company.clone() else {
                    self.client_setup(ui, &p);
                    return;
                };
                ui.label(RichText::new(crate::variant::app_name()).font(theme::semibold(22.0)).color(p.text));
                ui.label(RichText::new(t!("Suporte para {}", company.name)).size(13.0).color(p.text2));
                ui.add_space(18.0);
                // ID.
                card(&p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(t!("SEU ID")).font(theme::semibold(11.0)).extra_letter_spacing(0.8).color(p.muted));
                        match self.status.clone() {
                            Status::Online(id) => {
                                ui.horizontal(|ui| {
                                    let text = pretty_id(&id);
                                    let tw = ui.painter().layout_no_wrap(text.clone(), theme::mono(34.0), p.text).size().x + 36.0;
                                    ui.add_space(((ui.available_width() - tw) / 2.0).max(0.0));
                                    ui.label(RichText::new(&text).font(theme::mono(34.0)).color(p.text));
                                    if theme::icon_button(ui, Icon::Copy, t!("Copiar ID"), false).clicked() {
                                        copy(ui, &text);
                                        self.toast(t!("ID copiado."));
                                    }
                                });
                            }
                            Status::Connecting => {
                                ui.spinner();
                            }
                            Status::Offline(r) => {
                                ui.add(egui::Label::new(RichText::new(t!("Sem conexão com o servidor da empresa: {}", r)).size(12.0).color(p.danger)).wrap());
                            }
                        }
                    });
                });
                ui.add_space(14.0);
                // Falando com um técnico: digitar o código que ele passou.
                if self.features.iter().any(|f| f == elo_proto::ctrl::FEATURE_TECH_CODE) {
                    self.tech_code_card(ui, &p);
                    ui.add_space(14.0);
                }
                // Pedir ajuda.
                card(&p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match self.help.clone() {
                        None => {
                            ui.label(RichText::new(t!("Precisa de ajuda?")).font(theme::semibold(16.0)).color(p.text));
                            ui.label(RichText::new(t!("Conte o que está acontecendo (opcional) e chame um técnico.")).size(12.5).color(p.text2));
                            ui.add_space(10.0);
                            ui.add(egui::TextEdit::multiline(&mut self.help_text).desired_rows(3).hint_text(t!("Ex.: a impressora não imprime")).desired_width(f32::INFINITY));
                            ui.add_space(12.0);
                            let online = matches!(self.status, Status::Online(_));
                            if big_button(ui, &p, t!("Pedir ajuda"), online).clicked() {
                                let t = std::mem::take(&mut self.help_text);
                                let _ = self.control.tx.send(Command::RequestHelp(t));
                                // Código na tela para o técnico (servidor sem o código do técnico).
                                if !self.features.iter().any(|f| f == elo_proto::ctrl::FEATURE_TECH_CODE) && self.features.iter().any(|f| f == elo_proto::ctrl::FEATURE_SUPPORT_CODE) {
                                    let _ = self.control.tx.send(Command::SupportCode);
                                }
                            }
                        }
                        Some(None) => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(t!("Pedido enviado. Os técnicos já foram avisados.")).font(theme::semibold(14.0)).color(p.text));
                            });
                            ui.label(RichText::new(t!("Deixe o Elo aberto. Quando aparecer o pedido de acesso, confira o nome do técnico e aceite.")).size(12.5).color(p.text2));
                            ui.add_space(8.0);
                            self.support_code_card(ui, &p);
                            if theme::secondary(ui, None, t!("Cancelar pedido")).clicked() {
                                let _ = self.control.tx.send(Command::CancelHelp);
                                self.help = None;
                                self.support_code = None;
                            }
                        }
                        Some(Some(name)) => {
                            ui.horizontal(|ui| {
                                icons::icon(ui, Icon::Check, 16.0, p.success);
                                ui.label(RichText::new(t!("{} vai atender você.", name)).font(theme::semibold(14.0)).color(p.text));
                            });
                            ui.label(RichText::new(t!("Quando aparecer o pedido de acesso, confira se o nome é esse e aceite.")).size(12.5).color(p.text2));
                            self.support_code_card(ui, &p);
                        }
                    }
                });
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    let text = t!("Só técnicos aprovados acessam, com o seu aceite ou o código que você passar, e você pode encerrar a qualquer momento.");
                    let tw = ui.painter().layout_no_wrap(text.into(), egui::FontId::proportional(11.5), p.muted).size().x + 18.0;
                    ui.add_space(((ui.available_width() - tw) / 2.0).max(0.0));
                    icons::icon(ui, Icon::Lock, 12.0, p.muted);
                    ui.label(RichText::new(text).size(11.5).color(p.muted));
                });
            });
        });
    }

    /// Elo Cliente: o código que o técnico passou. Com ele, o pedido vai só
    /// para esse técnico, que entra sem pedir aceite.
    fn tech_code_card(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        if self.tech_claim.as_ref().is_some_and(|c| c.3 <= now) {
            self.tech_claim = None;
        }
        card(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some((_, _, name, _)) = self.tech_claim.clone() {
                ui.horizontal(|ui| {
                    icons::icon(ui, Icon::Check, 16.0, p.success);
                    ui.label(RichText::new(t!("{} vai entrar agora.", name)).font(theme::semibold(14.0)).color(p.text));
                });
                ui.label(RichText::new(t!("Você não precisa aceitar: o código que você digitou já autorizou só esse técnico. Dá para encerrar o acesso a qualquer momento.")).size(12.5).color(p.text2));
                ui.add_space(8.0);
                if theme::secondary(ui, None, t!("Cancelar")).clicked() {
                    self.tech_claim = None;
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
                return;
            }
            ui.label(RichText::new(t!("Falando com um técnico?")).font(theme::semibold(16.0)).color(p.text));
            ui.label(RichText::new(t!("Digite o código que ele passou. Só esse técnico recebe o pedido e entra, sem você precisar aceitar.")).size(12.5).color(p.text2));
            ui.add_space(10.0);
            let online = matches!(self.status, Status::Online(_));
            let mut go = false;
            ui.horizontal(|ui| {
                // Campo e botão no meio, como o resto do cartão.
                ui.add_space(((ui.available_width() - 240.0) / 2.0).max(0.0));
                let r = ui.add(egui::TextEdit::singleline(&mut self.claim_input).font(theme::mono(20.0)).hint_text("000 000").char_limit(9).desired_width(150.0));
                let digits = self.claim_input.chars().filter(|c| c.is_ascii_digit()).count();
                go = (theme::primary(ui, None, t!("Conectar"), None).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))) && digits == 6 && online;
            });
            if go {
                let code: String = self.claim_input.chars().filter(|c| c.is_ascii_digit()).collect();
                let message = self.help_text.trim().to_string();
                let _ = self.control.tx.send(Command::ClaimTechCode { code, message });
            }
        });
    }

    /// Elo Cliente: o código de suporte na tela, para ditar ao técnico.
    fn support_code_card(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        if self.support_code.as_ref().is_some_and(|(_, exp)| *exp <= now) {
            self.support_code = None;
        }
        let Some((code, exp)) = self.support_code.clone() else { return };
        ui.add_space(10.0);
        egui::Frame::new().fill(theme::alpha(p.accent, 0.08)).stroke(Stroke::new(1.0, theme::alpha(p.accent, 0.35))).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(t!("Falando com um técnico? Passe este código:")).size(12.5).color(p.text2));
            let pretty = if code.len() == 6 { format!("{} {}", &code[..3], &code[3..]) } else { code.clone() };
            ui.label(RichText::new(pretty).font(theme::mono(30.0)).color(p.text));
            ui.add(egui::Label::new(RichText::new(t!("Com ele, o técnico aprovado entra sem pedir aceite. Vale uma vez, por mais {} min.", (exp.saturating_sub(now)).div_ceil(60))).size(11.5).color(p.muted)).wrap());
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(20));
        ui.add_space(8.0);
    }

    /// Primeira abertura do Elo Cliente: colar o convite.
    fn client_setup(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.add_space(30.0);
        theme::logo(ui, 44.0, Icon::Remote);
        ui.add_space(10.0);
        ui.label(RichText::new(crate::variant::app_name()).font(theme::semibold(22.0)).color(p.text));
        ui.label(RichText::new(t!("Cole o código de convite enviado pela empresa que dá suporte a este computador.")).size(13.0).color(p.text2));
        ui.add_space(16.0);
        card(p).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::TextEdit::multiline(&mut self.invite_input).desired_rows(3).font(theme::mono(12.0)).hint_text("ELO2-…").desired_width(f32::INFINITY));
            ui.add_space(12.0);
            let valid = Invite::decode(&self.invite_input);
            if let Some(i) = &valid {
                invite_summary(ui, p, i);
                ui.add_space(6.0);
            } else if !self.invite_input.trim().is_empty() {
                ui.label(RichText::new(t!("Esse código não parece completo: confira se copiou tudo (começa com ELO).")).size(12.0).color(p.danger));
                ui.add_space(6.0);
            }
            if big_button(ui, p, t!("Conectar à empresa"), valid.is_some()).clicked() {
                let text = std::mem::take(&mut self.invite_input);
                if let Err(e) = self.join_invite(&text) {
                    self.error(e);
                    self.invite_input = text;
                }
            }
        });
        ui.add_space(12.0);
        ui.label(RichText::new(t!("Depois de conectado, este computador só recebe conexões dos técnicos da empresa, sempre com o seu aceite na tela.")).size(11.5).color(p.muted));
    }
}

/// O que o convite diz, antes de confirmar: empresa, servidor, se a conexão é
/// cifrada e se só técnicos aprovados entram. O convite não tem assinatura:
/// quem conferir aqui sabe para onde o computador vai se ligar.
pub fn invite_summary(ui: &mut egui::Ui, p: &Palette, i: &Invite) {
    ui.label(RichText::new(t!("Empresa: {}", i.name)).size(12.5).color(p.success));
    ui.label(RichText::new(t!("Servidor: {}", i.address)).font(theme::mono(11.5)).color(p.text2));
    if !i.tls && !i.address.starts_with("wss://") {
        ui.add(egui::Label::new(RichText::new(t!("Atenção: este servidor não usa conexão cifrada (TLS). Só continue se a empresa confirmou que é isso mesmo.")).size(11.5).color(p.danger)).wrap());
    }
    if i.ca.is_empty() {
        ui.add(egui::Label::new(RichText::new(t!("Convite sem a chave dos técnicos: o computador vai aceitar a chave que o servidor informar no primeiro contato.")).size(11.5).color(p.warning)).wrap());
    } else if let Some(k) = elo_proto::cert::key_from_hex(&i.ca) {
        ui.label(RichText::new(t!("Só técnicos aprovados pela empresa (chave {})", elo_proto::cert::fingerprint(&k))).size(11.5).color(p.text2));
    }
}
