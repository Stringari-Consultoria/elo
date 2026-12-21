// SPDX-FileCopyrightText: 2026 Gabriel Stringari
// SPDX-License-Identifier: AGPL-3.0-only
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

function etiqueta(texto, tipo) { return el("span", { class: "etiqueta " + (tipo || "") }, texto); }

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
    ["Impressão digital", s.impressao ? el("span", { class: "mono quebra" }, s.impressao) : null],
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

  tabela("ativas", ["Acessado", "Quem acessa", "Começou", "Duração"],
    e.ativas.map((x) => [quem(x.nome_anfitriao, x.anfitriao), quem(x.nome_visualizador, x.visualizador), data(x.inicio), duracao(agora - x.inicio)]),
    "Nenhuma sessão agora.");

  tabela("online", ["Computador", "Sistema", "IP", "Conectado"],
    e.online.map((x) => [quem(x.nome, x.id), x.sistema || "–", el("span", { class: "mono" }, x.ip || "–"), ha(x.desde, agora)]),
    "Nenhum computador conectado.");

  tabela("tecnicos", ["Técnico", "Usuário", "Situação", "Desde"],
    e.tecnicos.map((t) => [
      el("span", null, t.nome || t.usuario, " ", t.admin ? etiqueta("admin") : null, t.sso ? etiqueta("conta da organização") : null),
      el("span", { class: "mono" }, t.usuario),
      t.online ? etiqueta("online", "ok") : etiqueta("offline", "apagada"),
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
    $("vivo").classList.remove("parado");
    $("vivo-texto").textContent = "ao vivo";
    desenhar(e);
    if (!timer) timer = setInterval(carregar, 5000);
  } catch (err) {
    if (err.status === 401) return mostrarEntrar();
    $("vivo").classList.add("parado");
    $("vivo-texto").textContent = ultimo ? "sem resposta há " + duracao((Date.now() - ultimo) / 1000) : "sem resposta";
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
  $("atualizacao-msg").textContent = "Verificando…";
  try {
    const s = await api("verificar", {});
    $("atualizacao-msg").textContent = s.erro ? "" : (s.disponivel ? "Versão " + s.disponivel + " disponível." : "Este servidor já está na versão mais nova.");
    await carregar();
  } catch (err) {
    $("atualizacao-msg").textContent = err.message;
  } finally {
    b.disabled = false;
  }
});

$("atualizar").addEventListener("click", async () => {
  const ativas = Number($("n-ativas").textContent) || 0;
  const aviso = ativas ? "\n\nHá " + ativas + " sessão(ões) em andamento: elas caem e reconectam quando o servidor voltar." : "";
  if (!confirm("Atualizar o servidor agora? Ele reinicia em seguida." + aviso)) return;
  const b = $("atualizar");
  b.disabled = true;
  try {
    const r = await api("atualizar", {});
    $("atualizacao-msg").textContent = r.mensagem;
  } catch (err) {
    $("atualizacao-msg").textContent = err.message;
  } finally {
    b.disabled = false;
  }
});

carregar();
