# Elo como Flatpak

Arquivos do Elo para instalar como Flatpak, com o ID `br.com.stringariconsultoria.elo`:

- `br.com.stringariconsultoria.elo.desktop`: o atalho (instalar em `share/applications/`);
- `br.com.stringariconsultoria.elo.metainfo.xml`: a descrição para as lojas de aplicativos
  (instalar em `share/metainfo/`);
- o ícone é o de sempre, `packaging/icons/elo.svg` (instalar como
  `share/icons/hicolor/scalable/apps/br.com.stringariconsultoria.elo.svg`).

Confira com `desktop-file-validate` e `appstreamcli validate`.

## Gerar o pacote

`br.com.stringariconsultoria.elo.yml` é o manifesto para gerar um `.flatpak` próprio (não é
o do Flathub). Compila com `flatpak-builder` a 0.2.21, no runtime GNOME 51 (x86_64).

Precisa do `flatpak-builder` e, do Flathub:

```sh
flatpak install flathub org.gnome.Platform//51 org.gnome.Sdk//51 \
  org.freedesktop.Sdk.Extension.rust-stable//26.08 org.freedesktop.Sdk.Extension.llvm22//26.08
```

Nesta pasta:

```sh
# Compila e instala para o usuário atual.
flatpak-builder --user --install --force-clean build-dir br.com.stringariconsultoria.elo.yml
# Ou gera o arquivo .flatpak.
flatpak-builder --repo=repo --force-clean build-dir br.com.stringariconsultoria.elo.yml
flatpak build-bundle repo elo.flatpak br.com.stringariconsultoria.elo
```

O build não usa a internet: as dependências estão em `generated-sources.json`, gerado do
`Cargo.lock` pelo `flatpak-cargo-generator.py` (flatpak/flatpak-builder-tools). Numa versão
nova, troque `tag` e `commit` no manifesto e gere esse arquivo de novo.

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
| D-Bus | conecta direto | por um repassador do próprio Elo (abaixo) |

O `xdg-dbus-proxy` até a 0.1.5, por onde passa o D-Bus de todo Flatpak, derruba as conexões
do `zbus` 6 (a biblioteca que o Elo usa para os portais), que manda a autenticação sem esperar as respostas.
Por isso, no Flatpak, o Elo se executa de novo ao abrir, com o endereço do D-Bus apontando
para um socket dele, e repassa as conexões passo a passo
(`crates/core/src/flatpak_dbus.rs`).

## Uso de IA

A maior parte do código do Elo, inclusive os arquivos desta pasta e o manifesto, foi escrita com a ajuda do
Claude Code (Anthropic), com revisão e testes do autor. Os commits feitos assim levam a
linha `Co-Authored-By: Claude`.
