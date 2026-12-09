#!/bin/bash
# Старт вузла: віртуальний екран, звук, VNC лише на localhost, агент.
set -euo pipefail
LU4_DIR=${LU4_DIR:-/opt/lu4}
export XDG_RUNTIME_DIR=/tmp/runtime-$(id -u) HOME=${HOME:-/home/lu4}
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
mkdir -p "$HOME/dialogues"

Xvfb :99 -screen 0 1280x800x24 -nolisten tcp &
for _ in $(seq 50); do [ -e /tmp/.X11-unix/X99 ] && break; sleep 0.1; done
openbox >/dev/null 2>&1 &

# Звук: Zoom грає в zoom_out, lu4 слухає zoom_out.monitor і говорить у lu4_voice, Zoom бере мікрофон lu4_mic.
pulseaudio --start --exit-idle-time=-1 --disallow-exit --log-target=stderr
pactl unload-module module-suspend-on-idle 2>/dev/null || true
pactl load-module module-null-sink sink_name=zoom_out sink_properties=device.description=zoom_out >/dev/null
pactl load-module module-null-sink sink_name=lu4_voice sink_properties=device.description=lu4_voice >/dev/null
pactl load-module module-remap-source master=lu4_voice.monitor source_name=lu4_mic source_properties=device.description=lu4_mic >/dev/null
pactl set-default-sink zoom_out
pactl set-default-source lu4_mic

# Екран для панелі керування: лише localhost, назовні не відкривається; доступ тільки через агента.
x11vnc -display :99 -localhost -rfbport 5900 -forever -shared -nopw -quiet -bg -o /tmp/x11vnc.log

# Zoom стартує одразу, щоб зберігалися вхід і налаштування між зустрічами.
zoom >/tmp/zoom.log 2>&1 &

export LU4_NODE_BIN=${LU4_NODE_BIN:-$LU4_DIR/lu4-node}
exec python3 "$LU4_DIR/agent.py"
