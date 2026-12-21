#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Gabriel Stringari
# SPDX-License-Identifier: AGPL-3.0-only
"""Gera o latest.json da atualização automática (o CI assina em seguida).

Uso: scripts/manifesto.py <versão> <pasta com os pacotes> > latest.json
Exige os dez pacotes da release (Elo e Elo Cliente) e os quatro do servidor
avulso; falta algum = erro (não publica pela metade).
"""
import hashlib
import json
import os
import sys

TIPOS = [
    ("windows-x64", "-windows-x64-setup.exe"),
    ("windows-x64-zip", "-windows-x64.zip"),
    ("macos", "-macos.dmg"),
    ("linux-x86_64", "-linux-x86_64.tar.gz"),
    ("linux-x86_64-deb", "_amd64.deb"),
]
# Servidor avulso (atualizado pelo elo-server --atualizar): .deb e .tar.gz por arquitetura.
SERVIDOR = [
    ("servidor-deb-amd64", "_amd64.deb"),
    ("servidor-deb-arm64", "_arm64.deb"),
    ("servidor-linux-x86_64", "-linux-x86_64.tar.gz"),
    ("servidor-linux-aarch64", "-linux-aarch64.tar.gz"),
]
# O Elo Cliente tem os mesmos tipos do app, com "-cliente" na chave.
TODOS = TIPOS + [(c + "-cliente", f) for c, f in TIPOS] + SERVIDOR


def descrever(caminho: str) -> dict:
    with open(caminho, "rb") as f:
        dados = f.read()
    return {"name": os.path.basename(caminho), "sha256": hashlib.sha256(dados).hexdigest(), "size": len(dados)}


def main() -> int:
    versao, pasta = sys.argv[1], sys.argv[2]
    assets = {}
    for nome in sorted(os.listdir(pasta)):
        if nome.lower().startswith("elo-server") or nome.lower().startswith("elo_server"):
            for chave, fim in SERVIDOR:
                if nome.endswith(fim) and versao in nome:
                    assets[chave] = descrever(os.path.join(pasta, nome))
            continue
        cliente = nome.lower().startswith("elo-cliente") or nome.lower().startswith("elo_cliente")
        for chave, fim in TIPOS:
            chave = chave + "-cliente" if cliente else chave
            if nome.endswith(fim) and versao in nome:
                assets[chave] = descrever(os.path.join(pasta, nome))
    faltando = [c for c, _ in TODOS if c not in assets]
    if faltando:
        print(f"pacotes faltando para {versao}: {', '.join(faltando)}", file=sys.stderr)
        return 1
    manifesto = {
        "version": versao,
        "base_url": f"https://github.com/Stringari-Consultoria/elo/releases/download/v{versao}/",
        "assets": assets,
    }
    json.dump(manifesto, sys.stdout, indent=2, sort_keys=True)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
