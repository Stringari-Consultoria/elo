# Elo como Flatpak

Arquivos do Elo para instalar como Flatpak, com o ID `br.com.stringariconsultoria.elo`:

- `br.com.stringariconsultoria.elo.desktop`: o atalho (instalar em `share/applications/`);
- `br.com.stringariconsultoria.elo.metainfo.xml`: a descrição para as lojas de aplicativos
  (instalar em `share/metainfo/`);
- o ícone é o de sempre, `packaging/icons/elo.svg` (instalar como
  `share/icons/hicolor/scalable/apps/br.com.stringariconsultoria.elo.svg`).

Confira com `desktop-file-validate` e `appstreamcli validate`.

## O que muda dentro do Flatpak

O Elo percebe que roda como Flatpak pela variável `FLATPAK_ID` e então:

| | Fora do Flatpak | Dentro do Flatpak |
|---|---|---|
| Atualizações | baixa e instala sozinho | não verifica: chegam pelo Flatpak |
| Iniciar com o computador | grava `~/.config/autostart` | pede ao portal Background |
| Fim da sessão (desligar, sair da conta) | logind + gerenciador de sessão do GNOME | logind (se permitido) + portal Inhibit |
| Entrar sozinho se a sessão cair (GDM) | `pkexec` | não aparece |
| Rolagem suave (`/dev/uinput`) | regra do udev | só com acesso ao dispositivo |
| Janela | `br.com.stringari.elo` | o ID do Flatpak (o sistema acha o ícone) |

## Uso de IA

A maior parte do código do Elo, inclusive estes arquivos, foi escrita com a ajuda do
Claude Code (Anthropic), com revisão e testes do autor. Os commits feitos assim levam a
linha `Co-Authored-By: Claude`.
