<!-- SPDX-FileCopyrightText: 2026 Gabriel Stringari -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# Servidor do Elo no Kubernetes

Manifestos [Kustomize](https://kustomize.io) (já vem no `kubectl`) para o
servidor do Elo: um Deployment de uma réplica, um volume para os dados e um
Service `LoadBalancer` na porta 21116/TCP.

```sh
kubectl apply -k packaging/kubernetes
kubectl -n elo rollout status deploy/elo-server
kubectl -n elo get svc elo-server          # IP externo
```

## Ligar os apps

Pegue a impressão digital do certificado autoassinado:

```sh
kubectl -n elo exec deploy/elo-server -- elo-server --impressao --data /dados
```

Nos apps, em **Configurações → Servidor**, desligue "Rodar o servidor neste
computador" e use `<ip-externo>:21116` com essa impressão digital.

O primeiro administrador é criado pelo app (Configurações → Conta de técnico),
com o código de primeiro acesso:

```sh
kubectl -n elo exec deploy/elo-server -- elo-server --primeiro-acesso --data /dados
```

## Painel no navegador

`https://<ip-externo>:21116/painel`: entre com um técnico **administrador**.
O painel mostra os computadores online, as sessões em andamento e as últimas,
os técnicos, a organização e a atualização. O certificado é autoassinado, então
o navegador avisa na primeira vez. Sem expor nada:

```sh
kubectl -n elo port-forward deploy/elo-server 21116:21116
# https://127.0.0.1:21116/painel
```

## Atualização

O padrão é **automático**: imagem `latest`, `imagePullPolicy: Always` e
`--atualizacao reiniciar`. O servidor verifica o manifesto assinado da release
de 6 em 6 horas. Quando há versão nova e nenhuma sessão em andamento, ele sai, e
o Kubernetes sobe o contêiner de novo baixando a imagem nova. O painel também
tem o botão **Atualizar agora**.

Para **fixar a versão**, edite `kustomization.yaml` com `newTag: "0.2.16"`,
por exemplo, e troque `--atualizacao reiniciar` por `--atualizacao avisar` em
`deployment.yaml`. O painel passa só a avisar que há versão nova. Para
atualizar, troque a etiqueta e rode `kubectl apply -k` de novo.

## Atrás de Ingress, Cloudflare Tunnel ou outro proxy

Os apps também falam WebSocket (`wss://seu-dominio`) na mesma porta, e o painel
fica em `https://seu-dominio/painel`. Com o TLS feito pelo proxy, em
`deployment.yaml`:

- troque `--self-signed` por `--no-tls`;
- adicione `--proxy-confiavel` com a rede dos pods do proxy (ex.: `10.0.0.0/8`).
  Sem isso, o servidor recusa conexões sem TLS e ignora o IP real informado
  pelo proxy;
- troque as sondas `httpGet` por `tcpSocket` na porta `elo`: o kubelet não é um
  proxy confiável.

O Service pode virar `ClusterIP`. Nos apps, use `wss://seu-dominio` com a
impressão digital vazia.

## Backup

Tudo fica no volume `elo-server-dados`: IDs, técnicos, empresas, o
certificado e o histórico de sessões (nunca o conteúdo, que é cifrado de ponta
a ponta). Faça backup dele. Perder o certificado obriga a colar a impressão
digital de novo em todos os apps.
