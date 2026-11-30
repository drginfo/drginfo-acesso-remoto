#!/usr/bin/env bash
# DRGinfo: publica um pacote de release (offline ou portatil) no servidor de downloads.
# Nao sobrescreve nenhum arquivo existente e aceita apenas os nomes de pacote previstos.
# Uso: bash publicar-pacote-vps.sh ZIP_LOCAL SHA256 VERSAO NOME_PUBLICADO [usuario@servidor]
set -euo pipefail

# Confere a quantidade de argumentos: 4 obrigatorios e 1 opcional (servidor).
if (( $# < 4 || $# > 5 )); then
  echo 'Uso: publicar-pacote-vps.sh ZIP_LOCAL SHA256 VERSAO NOME_PUBLICADO [usuario@servidor]' >&2
  exit 2
fi

archive="$1"
sha="${2,,}"                      # converte o hash para minusculas, formato que o sha256sum usa
versao="$3"
nome="$4"
host="${5:-vpsdrg}"               # servidor padrao: o alias SSH "vpsdrg"

# Aceita somente os dois nomes de pacote previstos. Qualquer outro nome e recusado.
case "$nome" in
  DRGinfo-Instalador-Offline-Windows-x64.zip|DRGinfo-Portatil-Windows-x64.zip) ;;
  *) echo 'Nome de pacote nao permitido.' >&2; exit 2 ;;
esac

[[ "$versao" =~ ^[a-zA-Z0-9._-]{1,60}$ ]] || { echo 'Versao invalida.' >&2; exit 2; }
[[ "$sha" =~ ^[a-f0-9]{64}$ ]] || { echo 'Hash invalido.' >&2; exit 2; }
[[ -f "$archive" && ! -L "$archive" ]] || { echo 'Arquivo local nao encontrado ou e um link.' >&2; exit 2; }

# 1. Confere o hash do arquivo local antes de qualquer envio.
echo "$sha  $archive" | sha256sum -c -

destdir="/srv/drginfo-downloads/rustdesk/drginfo-acesso-remoto/pacotes/$versao"

# 2. No servidor: recusa se o pacote ja existir e cria a pasta da versao.
ssh -o BatchMode=yes "$host" "test ! -e '$destdir/$nome' && mkdir -p '$destdir' && test ! -e '$destdir/.upload.zip'"

# 3. Envia para um nome temporario.
scp -B "$archive" "$host:$destdir/.upload.zip"

# 4. No servidor: confere o hash do arquivo recebido e so entao renomeia (mv -n nao sobrescreve).
ssh -o BatchMode=yes "$host" "cd '$destdir' && echo '$sha  .upload.zip' | sha256sum -c - && chmod 0644 .upload.zip && mv -n .upload.zip '$nome' && test -s '$nome'"

echo "URL publicada: https://downloads.drginfo.com.br/rustdesk/drginfo-acesso-remoto/pacotes/$versao/$nome"
echo 'Confirme HTTPS 200 e o SHA-256 servido antes de distribuir.'
