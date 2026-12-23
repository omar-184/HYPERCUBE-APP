#!/usr/bin/env bash
# Fails when a download is larger than it may be, so that it does not grow
# unseen. Raise a limit in ci.yml only together with what made it grow.
# Usage: scripts/check-size.sh FILE MEGABYTES
set -euo pipefail
size=$(( ($(wc -c < "$1") + 1048575) / 1048576 ))
echo "$(basename "$1"): $size MB (at most $2)"
if [ "$size" -gt "$2" ]; then
  echo "::error::$(basename "$1") is $size MB; at most $2 MB is allowed (scripts/check-size.sh)"
  exit 1
fi
