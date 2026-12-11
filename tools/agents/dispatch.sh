#!/usr/bin/env bash
# usage: dispatch.sh <agent> <task-name> "<prompt>"   -> logs to $LOGDIR/<task-name>.<agent>.log
set -u
LOGDIR="${LOGDIR:-C:/Users/Albert/AppData/Local/Temp/claude/s/640780078256/scratchpad/agents}"
mkdir -p "$LOGDIR"
cd "$(dirname "$0")/../.." || exit 1
start=$(date +%s)
timeout 3600 opencode run --agent "$1" --auto "$3" > "$LOGDIR/$2.$1.log" 2>&1
echo "exit=$? secs=$(( $(date +%s)-start ))" >> "$LOGDIR/$2.$1.log"
