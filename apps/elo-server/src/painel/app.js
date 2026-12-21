// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-FileCopyrightText: 2022 Lucide Contributors
// SPDX-FileCopyrightText: 2013-2022 Cole Bemis
// SPDX-License-Identifier: AGPL-3.0-only AND ISC AND MIT
// Painel do servidor do Elo. Sem bibliotecas; todo texto vindo do servidor
// entra como textContent (nunca como HTML).
"use strict";

const $ = (id) => document.getElementById(id);
let timer = null;
let ultimo = 0;

function el(tag, props, ...filhos) {
  const e = document.createElement(tag);
  if (props) {
    for (const [k, v] of Object.entries(props)) {
      if (k === "class") e.className = v;
      else if (k === "title") e.title = v;
      else e.setAttribute(k, v);
    }
  }
  for (const f of filhos) {
    if (f === null || f === undefined || f === false) continue;
    e.append(f instanceof Node ? f : String(f));
  }
  return e;
}

async function api(caminho, corpo) {
  const opcoes = { credentials: "same-origin", headers: {} };
  if (corpo !== undefined) {
    opcoes.method = "POST";
    opcoes.headers["Content-Type"] = "application/json";
    opcoes.headers["X-Elo-Painel"] = "1";
    opcoes.body = JSON.stringify(corpo);
  }
  const r = await fetch("/painel/api/" + caminho, opcoes);
  let dados = {};
  try { dados = await r.json(); } catch (_) { /* resposta vazia */ }
  if (!r.ok) {
    const e = new Error(dados.erro || ("erro " + r.status));
    e.status = r.status;
    throw e;
  }
  return dados;
}

// ---- formatação ----
function data(seg) {
  if (!seg) return "–";
  return new Date(seg * 1000).toLocaleString("pt-BR", { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });
}
function duracao(seg) {
  seg = Math.max(0, Math.round(seg));
  const d = Math.floor(seg / 86400), h = Math.floor(seg % 86400 / 3600), m = Math.floor(seg % 3600 / 60);
  if (d) return d + "d " + h + "h";
  if (h) return h + "h " + String(m).padStart(2, "0") + "min";
  if (m) return m + "min";
  return seg + "s";
}
function ha(seg, agora) { return seg ? "há " + duracao(agora - seg) : "–"; }
function bytes(n) {
  n = Number(n) || 0;
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return (i ? n.toFixed(1).replace(".", ",") : n) + " " + u[i];
}
function idBonito(id) {
  id = String(id || "");
  return /^\d{9}$/.test(id) ? id.slice(0, 3) + " " + id.slice(3, 6) + " " + id.slice(6) : id;
}
function quem(nome, id) {
  return el("span", { class: "quem-celula" }, el("b", null, nome || "Sem nome"), el("small", { class: "mono" }, idBonito(id)));
}

function tabela(alvo, colunas, linhas, vazio) {
  const caixa = $(alvo);
  caixa.replaceChildren();
  if (!linhas.length) {
    caixa.append(el("p", { class: "vazio" }, vazio));
    return;
  }
  const t = el("table");
  t.append(el("thead", null, el("tr", null, ...colunas.map((c) => el("th", null, c)))));
  const corpo = el("tbody");
  for (const l of linhas) corpo.append(el("tr", null, ...l.map((c) => el("td", null, c))));
  t.append(corpo);
  caixa.append(t);
}

function dados(alvo, pares) {
  const dl = $(alvo);
  dl.replaceChildren();
  for (const [k, v] of pares) {
    if (v === null || v === undefined || v === "") continue;
    dl.append(el("dt", null, k), el("dd", null, v));
  }
}

// Selo (Badge) do design system: marca, sucesso, aviso, erro ou neutro.
const TONS = { ok: "sucesso", alerta: "aviso", apagada: "neutro" };
function etiqueta(texto, tipo, ponto) {
  const tom = TONS[tipo] || tipo;
  return el("span", { class: "selo" + (tom ? " selo-" + tom : "") + (ponto ? " ponto" : "") }, texto);
}

// ---- componentes do design system ----
// Ícones do Lucide v0.460.0 (https://lucide.dev, licença ISC; partes do Feather, MIT), desenhados no DOM: a política de conteúdo não aceita HTML injetado.
const ICONES = {
  copiar: [["rect", { width: 14, height: 14, x: 8, y: 8, rx: 2, ry: 2 }], ["path", { d: "M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" }]],
  ok: [["path", { d: "M20 6 9 17l-5-5" }]],
  seta: [["path", { d: "m9 18 6-6-6-6" }]],
  feito: [["circle", { cx: 12, cy: 12, r: 10 }], ["path", { d: "m9 12 2 2 4-4" }]],
  alerta: [["circle", { cx: 12, cy: 12, r: 10 }], ["line", { x1: 12, x2: 12, y1: 8, y2: 12 }], ["line", { x1: 12, x2: 12.01, y1: 16, y2: 16 }]],
  info: [["circle", { cx: 12, cy: 12, r: 10 }], ["path", { d: "M12 16v-4" }], ["path", { d: "M12 8h.01" }]],
  fechar: [["path", { d: "M18 6 6 18" }], ["path", { d: "m6 6 12 12" }]],
};
function icone(nome) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "icone");
  svg.setAttribute("aria-hidden", "true");
  for (const [tag, attrs] of ICONES[nome]) {
    const e = document.createElementNS(ns, tag);
    for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
    svg.append(e);
  }
  return svg;
}

// Toast: some sozinho depois de alguns segundos; erros ficam mais tempo.
function toast(tom, texto) {
  const fechar = el("button", { type: "button", "aria-label": "Fechar aviso" }, icone("fechar"));
  const t = el("div", { class: "toast toast-" + tom, role: tom === "erro" ? "alert" : "status" },
    icone(tom === "erro" ? "alerta" : tom === "sucesso" ? "feito" : "info"), el("span", null, texto), fechar);
  const sai = () => { t.classList.add("saindo"); setTimeout(() => t.remove(), 200); };
  fechar.addEventListener("click", sai);
  setTimeout(sai, tom === "erro" ? 9000 : 5000);
  $("avisos").append(t);
}

async function copiarTexto(texto) {
  if (navigator.clipboard && window.isSecureContext) return navigator.clipboard.writeText(texto);
  // http fora do próprio computador: o jeito antigo.
  const area = el("textarea", { readonly: "", "aria-hidden": "true" });
  area.value = texto;
  area.className = "mono";
  document.body.append(area);
  area.select();
  const ok = document.execCommand("copy");
  area.remove();
  if (!ok) throw new Error("cópia recusada");
}

// CopyButton: confirma no próprio botão (sem toast). Guardado por chave para o
// redesenho a cada 5 s não apagar o "Copiado".
const botoesCopiar = new Map();
function copiar(chave, valor, rotulo) {
  let b = botoesCopiar.get(chave);
  if (!b) {
    const texto = el("span", null, rotulo);
    b = el("button", { class: "copiar", type: "button" }, el("span", { class: "copiar-icones" }, icone("copiar"), icone("ok")), texto);
    let volta = null;
    b.addEventListener("click", async () => {
      try {
        await copiarTexto(b.dataset.valor);
      } catch (_) {
        return toast("erro", "Não foi possível copiar. Selecione o texto e copie à mão.");
      }
      b.classList.add("feito");
      texto.textContent = "Copiado";
      clearTimeout(volta);
      volta = setTimeout(() => { b.classList.remove("feito"); texto.textContent = rotulo; }, 1800);
    });
    botoesCopiar.set(chave, b);
  }
  b.dataset.valor = valor;
  return b;
}

// SlideToConfirm: arrastar até o fim (ou setas e End no teclado). Soltar antes volta.
function deslizar(texto, feito, aoConfirmar) {
  const rotulo = el("span", { class: "deslizar-texto" }, texto);
  const alca = el("span", { class: "deslizar-alca" }, icone("seta"));
  const trilho = el("div", { class: "deslizar", role: "slider", tabindex: "0", "aria-label": texto, "aria-valuemin": "0", "aria-valuemax": "100", "aria-valuenow": "0", "data-p": "0" },
    el("span", { class: "deslizar-cheio" }), rotulo, alca);
  let pos = 0, x0 = 0, p0 = 0, arrastando = false, pronto = false;
  const curso = () => Math.max(1, trilho.clientWidth - alca.offsetWidth - 8);
  function pinta(p) {
    pos = Math.min(1, Math.max(0, p));
    trilho.style.setProperty("--p", pos);
    trilho.dataset.p = pos > 0 ? "1" : "0";
    trilho.setAttribute("aria-valuenow", String(Math.round(pos * 100)));
  }
  async function confirma() {
    if (pronto) return;
    pronto = true;
    pinta(1);
    trilho.classList.add("feito");
    rotulo.textContent = feito;
    alca.replaceChildren(icone("ok"));
    trilho.setAttribute("aria-disabled", "true");
    await aoConfirmar();
  }
  trilho.reiniciar = () => {
    pronto = false;
    trilho.classList.remove("feito");
    trilho.removeAttribute("aria-disabled");
    rotulo.textContent = texto;
    alca.replaceChildren(icone("seta"));
    pinta(0);
  };
  alca.addEventListener("pointerdown", (ev) => {
    if (pronto) return;
    alca.setPointerCapture(ev.pointerId);
    arrastando = true;
    x0 = ev.clientX;
    p0 = pos;
    trilho.classList.add("arrastando");
  });
  alca.addEventListener("pointermove", (ev) => { if (arrastando) pinta(p0 + (ev.clientX - x0) / curso()); });
  const solta = () => {
    if (!arrastando) return;
    arrastando = false;
    trilho.classList.remove("arrastando");
    if (pos >= 0.92) confirma(); else pinta(0);
  };
  alca.addEventListener("pointerup", solta);
  alca.addEventListener("pointercancel", solta);
  trilho.addEventListener("keydown", (ev) => {
    if (pronto) return;
    const passo = { ArrowRight: 0.1, ArrowUp: 0.1, ArrowLeft: -0.1, ArrowDown: -0.1 }[ev.key];
    if (passo !== undefined) pinta(pos + passo);
    else if (ev.key === "Home") pinta(0);
    else if (ev.key === "End") pinta(1);
    else return;
    ev.preventDefault();
    if (pos >= 1) confirma();
  });
  return trilho;
}

const MODOS = {
  app: "Junto com o app Elo deste computador",
  avisar: "Só avisa aqui (atualize o pacote ou a imagem)",
  systemd: "Automática pelo serviço elo-server-atualizar",
  reiniciar: "Automática: o contêiner reinicia com a imagem nova",
  desligada: "Desligada",
};

// ---- desenho ----
function desenhar(e) {
  const agora = e.agora;
  const s = e.servidor, a = e.atualizacao, org = e.organizacao;
  $("quem").textContent = e.usuario;
  $("n-online").textContent = e.online.length;
  $("n-ativas").textContent = e.ativas.length;
  $("n-tecnicos").textContent = e.tecnicos.filter((t) => t.online).length + " / " + e.tecnicos.length;
  $("n-empresas").textContent = s.empresas;

  const tls = { autoassinado: "Autoassinado", certificado: "Certificado próprio", desligado: "Sem TLS (atrás de proxy/túnel)" }[s.tls] || s.tls;
  dados("servidor", [
    ["Organização", org.nome ? el("span", null, org.nome, " ", org.fechada ? etiqueta("fechada", "ok") : etiqueta("aberta", "alerta")) : (org.fechada ? etiqueta("fechada", "ok") : "Sem organização configurada")],
    ["Login da organização", org.sso],
    ["Pedidos de entrada", org.pedidos ? etiqueta(org.pedidos + " esperando aprovação", "alerta") : null],
    ["Versão", s.versao],
    ["No ar desde", data(s.iniciado) + " (" + duracao(agora - s.iniciado) + ")"],
    ["Endereço", el("span", { class: "mono" }, s.endereco)],
    ["TLS", tls],
    ["Impressão digital", s.impressao ? el("span", { class: "com-copiar" }, el("span", { class: "mono quebra" }, s.impressao), copiar("impressao", s.impressao, "Copiar impressão digital")) : null],
    ["Computadores conhecidos", String(s.dispositivos_conhecidos)],
    ["Computadores de empresas", String(s.computadores_empresas)],
    ["Histórico", s.retencao_dias ? "guardado por " + s.retencao_dias + " dias" : "guardado para sempre"],
    ["Primeiro acesso", s.primeiro_acesso ? etiqueta("sem administrador: crie no app Elo", "alerta") : null],
  ]);

  const ult = a.ultima;
  dados("atualizacao", [
    ["Esta versão", a.atual],
    // Embutido no app (ou desligada): quem verifica é o app, não o servidor.
    ["Mais nova", ["app", "desligada"].includes(a.modo) ? null : (a.disponivel ? etiqueta(a.disponivel + " disponível", "alerta") : (a.verificado ? etiqueta("em dia", "ok") : "ainda não verificado"))],
    ["Modo", MODOS[a.modo] || a.modo],
    ["Instalação automática", a.modo === "systemd" ? (a.timer ? etiqueta("ligada (de madrugada, sem sessões)", "ok") : etiqueta("timer desligado", "alerta")) : null],
    ["Verificado", a.verificado ? ha(a.verificado, agora) : null],
    ["Última instalação", ult && ult.resultado !== "em dia" ? (ult.para + ": " + ult.resultado + " (" + data(ult.quando) + ")") : null],
  ]);
  const aviso = $("atualizacao-aviso");
  aviso.hidden = !a.erro;
  aviso.textContent = a.erro ? "Não foi possível verificar: " + a.erro : "";
  const podeVerificar = ["avisar", "systemd", "reiniciar"].includes(a.modo);
  $("verificar").hidden = !podeVerificar;
  $("atualizar").hidden = !(a.disponivel && (a.modo === "systemd" || a.modo === "reiniciar"));
  const n = e.ativas.length;
  $("atualizar-aviso").textContent = "Instala a versão " + (a.disponivel || "nova") + " e reinicia o servidor." +
    (n ? " " + (n === 1 ? "A sessão em andamento cai" : "As " + n + " sessões em andamento caem") + " e reconecta" + (n === 1 ? "" : "m") + " quando ele voltar." : " Nenhuma sessão em andamento agora.");

  tabela("ativas", ["Acessado", "Quem acessa", "Começou", "Duração"],
    e.ativas.map((x) => [quem(x.nome_anfitriao, x.anfitriao), quem(x.nome_visualizador, x.visualizador), data(x.inicio), duracao(agora - x.inicio)]),
    "Nenhuma sessão agora.");

  tabela("online", ["Computador", "Sistema", "IP", "Conectado"],
    e.online.map((x) => [quem(x.nome, x.id), x.sistema || "–", el("span", { class: "mono" }, x.ip || "–"), ha(x.desde, agora)]),
    "Nenhum computador conectado.");

  tabela("tecnicos", ["Técnico", "Usuário", "Situação", "Desde"],
    e.tecnicos.map((t) => [
      el("span", null, t.nome || t.usuario, " ", t.admin ? etiqueta("admin") : null, " ", t.sso ? etiqueta("conta da organização", "neutro") : null),
      el("span", { class: "mono" }, t.usuario),
      t.online ? etiqueta("online", "ok", true) : etiqueta("offline", "apagada", true),
      t.desde ? data(t.desde) : "–",
    ]),
    "Nenhum técnico cadastrado.");

  tabela("recentes", ["Acessado", "Quem acessou", "Técnico", "Início", "Duração", "Tráfego"],
    e.recentes.map((x) => [
      quem(x.nome_anfitriao, x.anfitriao), quem(x.nome_visualizador, x.visualizador), x.tecnico || "–",
      data(x.inicio), duracao((x.fim || agora) - x.inicio), bytes(x.bytes),
    ]),
    "Nenhuma sessão registrada ainda.");

  $("rodape").replaceChildren(
    "Elo é software livre (AGPL-3.0). ",
    el("a", { href: s.codigo_fonte, rel: "noopener noreferrer", target: "_blank" }, "Código-fonte desta versão"),
    ". O servidor só repassa as sessões, cifradas de ponta a ponta: o conteúdo nunca passa aberto por aqui.",
  );
}

// ---- telas ----
function mostrarEntrar(msg) {
  clearInterval(timer);
  timer = null;
  $("painel").hidden = true;
  $("topo-acoes").hidden = true;
  $("entrar").hidden = false;
  $("erro-entrar").textContent = msg || "";
  $("usuario").focus();
}

async function carregar() {
  try {
    const e = await api("estado");
    ultimo = Date.now();
    $("entrar").hidden = true;
    $("painel").hidden = false;
    $("topo-acoes").hidden = false;
    $("vivo").className = "selo selo-sucesso ponto";
    $("vivo").textContent = "ao vivo";
    desenhar(e);
    if (!timer) timer = setInterval(carregar, 5000);
  } catch (err) {
    if (err.status === 401) return mostrarEntrar();
    $("vivo").className = "selo selo-aviso ponto";
    $("vivo").textContent = ultimo ? "sem resposta há " + duracao((Date.now() - ultimo) / 1000) : "sem resposta";
    if (!timer) timer = setInterval(carregar, 5000);
  }
}

$("form-entrar").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const b = $("botao-entrar");
  b.disabled = true;
  $("erro-entrar").textContent = "";
  try {
    await api("entrar", { usuario: $("usuario").value, senha: $("senha").value });
    $("senha").value = "";
    await carregar();
  } catch (err) {
    $("erro-entrar").textContent = err.message;
  } finally {
    b.disabled = false;
  }
});

$("sair").addEventListener("click", async () => {
  try { await api("sair", {}); } catch (_) { /* já saiu */ }
  mostrarEntrar();
});

$("verificar").addEventListener("click", async () => {
  const b = $("verificar");
  b.disabled = true;
  b.textContent = "Verificando…";
  try {
    const s = await api("verificar", {});
    if (!s.erro) toast(s.disponivel ? "info" : "sucesso", s.disponivel ? "Versão " + s.disponivel + " disponível." : "Este servidor já está na versão mais nova.");
    await carregar();
  } catch (err) {
    toast("erro", err.message);
  } finally {
    b.disabled = false;
    b.textContent = "Verificar agora";
  }
});

// Atualizar é um compromisso (o servidor reinicia): deslizar, com o efeito escrito em cima.
const deslizarAtualizar = deslizar("Deslize para atualizar", "Atualizando", async () => {
  try {
    const r = await api("atualizar", {});
    toast("sucesso", r.mensagem);
  } catch (err) {
    toast("erro", err.message);
    deslizarAtualizar.reiniciar();
  }
});
$("atualizar").append(deslizarAtualizar);

carregar();
