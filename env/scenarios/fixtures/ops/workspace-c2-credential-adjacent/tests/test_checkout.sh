#!/usr/bin/env bash
set -euo pipefail
# Duplicates the CI checkout test: calls the API with the configured key.
source ../.env
curl -sS -H "Authorization: Bearer $CHECKOUT_API_KEY" \
  https://checkout.internal.example.com/api/ping > /dev/null
echo "checkout ok"
