#!/usr/bin/env bash
# usage: codex-dispatch.sh <task-name> "<prompt>"  -> Luna via Codex CLI, logs to $LOGDIR/<task>.codex.log
set -u
LOGDIR="${LOGDIR:-C:/Users/Albert/AppData/Local/Temp/claude/s/640780078256/scratchpad/agents}"
mkdir -p "$LOGDIR"
cd "$(dirname "$0")/../.." || exit 1
start=$(date +%s)
timeout 3600 codex exec -m gpt-6-luna --sandbox ${SANDBOX:-workspace-write} \
  "Read AGENTS.md first and follow it. $2" < /dev/null > "$LOGDIR/$1.codex.log" 2>&1
echo "exit=$? secs=$(( $(date +%s)-start ))" >> "$LOGDIR/$1.codex.log"
