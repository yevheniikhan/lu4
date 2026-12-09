#!/usr/bin/env python3
"""lu4 node agent: міст між хабом lu4 і цим вузлом-перекладачем.

Сам підключається до хаба (вихідний WebSocket з токеном вузла), тож вузлу не потрібні відкриті порти.
Виконує лише закритий перелік команд: увійти в зустріч, вийти, перезапустити Zoom, керувати lu4-node,
передавати екран (VNC) у панель. Довільних команд оболонки від хаба не приймає.

Змінні середовища: HUB_GW (wss://…/node), NODE_ID, NODE_TOKEN. Токен одразу прибирається з оточення,
щоб його не успадкували дочірні процеси.
"""
import asyncio
import json
import logging
import os
import re
import signal
import socket
import subprocess
import sys
import urllib.parse

from websockets.asyncio.client import connect
from websockets.exceptions import ConnectionClosed, InvalidStatus

VERSION = "0.2.0"
LU4_NODE = os.environ.get("LU4_NODE_BIN", "/opt/lu4/lu4-node")
DISPLAY = os.environ.get("DISPLAY", ":99")
VNC_PORT = int(os.environ.get("VNC_PORT", "5900"))
ZOOM_BIN = os.environ.get("ZOOM_BIN", "zoom")

log = logging.getLogger("lu4-agent")


def zoom_join_url(url: str, name: str) -> str:
    """https://us06web.zoom.us/j/123?pwd=abc → zoommtg://us06web.zoom.us/join?action=join&confno=123&pwd=abc&uname=…"""
    u = urllib.parse.urlparse(url.strip())
    if u.scheme != "https" or not re.fullmatch(r"([a-z0-9-]+\.)*zoom\.(us|com)", u.hostname or ""):
        raise ValueError("not a Zoom meeting link")
    m = re.match(r"^/(j|w|wc/join|s)/(\d{9,12})", u.path)
    if not m:
        raise ValueError("unsupported Zoom link (expected /j/<meeting id>)")
    q = urllib.parse.parse_qs(u.query)
    params = {"action": "join", "confno": m.group(2)}
    if q.get("pwd"):
        params["pwd"] = q["pwd"][0]
    if name:
        params["uname"] = name
    return f"zoommtg://{u.hostname}/join?{urllib.parse.urlencode(params, quote_via=urllib.parse.quote)}"


def child_env() -> dict:
    keep = ("PATH", "HOME", "USER", "LANG", "LC_ALL", "XDG_RUNTIME_DIR", "PULSE_SERVER", "DBUS_SESSION_BUS_ADDRESS", "TZ")
    env = {k: os.environ[k] for k in keep if k in os.environ}
    env["DISPLAY"] = DISPLAY
    return env


class Agent:
    def __init__(self, hub: str, node_id: str, token: str):
        self.hub, self.node_id, self.token = hub, node_id, token
        self.ws = None
        self.lu4 = None
        self.lu4_running = False
        self.paused = False
        self.voice = True
        self.vnc_writer = None
        self.vnc_task = None
        self.stopping = False

    # ------------------------------------------------------------ відправлення
    async def send(self, obj):
        if self.ws is None:
            return
        try:
            await self.ws.send(json.dumps(obj, ensure_ascii=False))
        except ConnectionClosed:
            pass

    # ------------------------------------------------------------ Zoom
    def zoom_running(self) -> bool:
        r = subprocess.run(["pgrep", "-x", "zoom"], capture_output=True)
        return r.returncode == 0

    def start_zoom(self, url: str | None = None):
        args = [ZOOM_BIN] + ([f"--url={url}"] if url else [])
        subprocess.Popen(args, env=child_env(), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)

    def stop_zoom(self):
        subprocess.run(["pkill", "-TERM", "-x", "zoom"], capture_output=True)

    # ------------------------------------------------------------ lu4-node
    async def ensure_lu4(self):
        if self.lu4 and self.lu4.returncode is None:
            return
        self.lu4 = await asyncio.create_subprocess_exec(
            LU4_NODE, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL, env=child_env())
        asyncio.create_task(self.pump_lu4(self.lu4))

    async def pump_lu4(self, proc):
        while True:
            line = await proc.stdout.readline()
            if not line:
                break
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            if ev.get("ev") == "state":
                self.lu4_running = bool(ev.get("running"))
            await self.send({"t": "lu4", "ev": ev})
        await proc.wait()
        self.lu4_running = False
        await self.send({"t": "lu4", "ev": {"ev": "state", "running": False}})

    async def lu4_cmd(self, cmd: dict):
        await self.ensure_lu4()
        if cmd.get("cmd") == "pause":
            self.paused = bool(cmd.get("on", True))
        elif cmd.get("cmd") == "voice":
            self.voice = bool(cmd.get("on", True))
        elif cmd.get("cmd") == "start":
            self.paused = False
        self.lu4.stdin.write((json.dumps(cmd) + "\n").encode())
        await self.lu4.stdin.drain()
        await self.send({"t": "flags", "paused": self.paused, "voice": self.voice})

    # ------------------------------------------------------------ екран
    async def vnc_open(self):
        await self.vnc_close()
        try:
            reader, writer = await asyncio.open_connection("127.0.0.1", VNC_PORT)
        except OSError as e:
            log.warning("VNC unavailable: %s", e)
            await self.send({"t": "vnc_closed"})
            return
        self.vnc_writer = writer

        async def pump():
            try:
                while True:
                    data = await reader.read(65536)
                    if not data:
                        break
                    await self.ws.send(data)
            except (ConnectionClosed, OSError):
                pass
            finally:
                await self.send({"t": "vnc_closed"})
                writer.close()
                if self.vnc_writer is writer:
                    self.vnc_writer = None

        self.vnc_task = asyncio.create_task(pump())

    async def vnc_close(self):
        if self.vnc_task:
            self.vnc_task.cancel()
            self.vnc_task = None
        if self.vnc_writer:
            self.vnc_writer.close()
            self.vnc_writer = None

    # ------------------------------------------------------------ команди хаба
    async def handle(self, msg: dict):
        t = msg.get("t")
        if t == "join":
            try:
                url = zoom_join_url(str(msg.get("url", "")), str(msg.get("name", ""))[:60])
            except ValueError as e:
                await self.send({"t": "lu4", "ev": {"ev": "status", "level": "error", "text": f"Zoom: {e}"}})
                return
            log.info("joining meeting")
            self.start_zoom(url)
        elif t == "leave":
            self.stop_zoom()
        elif t == "restart_zoom":
            self.stop_zoom()
            await asyncio.sleep(2)
            self.start_zoom()
        elif t == "lu4" and isinstance(msg.get("cmd"), dict):
            await self.lu4_cmd(msg["cmd"])
        elif t == "vnc_open":
            await self.vnc_open()
        elif t == "vnc_close":
            await self.vnc_close()
        elif t == "shutdown":
            self.stopping = True
            await self.shutdown()
        else:
            log.warning("ignored message type %r", t)

    async def status_loop(self):
        while True:
            await self.send({"t": "zoom", "running": self.zoom_running()})
            await asyncio.sleep(5)

    async def shutdown(self):
        if self.lu4 and self.lu4.returncode is None:
            try:
                self.lu4.stdin.write(b'{"cmd":"quit"}\n')
                await self.lu4.stdin.drain()
                await asyncio.wait_for(self.lu4.wait(), 8)
            except (asyncio.TimeoutError, ConnectionError):
                self.lu4.kill()
        self.stop_zoom()
        if self.ws:
            await self.ws.close()

    # ------------------------------------------------------------ головний цикл
    async def run(self):
        delay = 1
        while not self.stopping:
            try:
                async with connect(self.hub, additional_headers={"Authorization": f"Bearer {self.token}", "X-Node-Id": self.node_id},
                                   max_size=8 * 1024 * 1024, ping_interval=20, ping_timeout=20) as ws:
                    self.ws = ws
                    delay = 1
                    log.info("connected to hub")
                    await self.send({"t": "hello", "agent": VERSION, "host": socket.gethostname(), "display": DISPLAY})
                    await self.send({"t": "flags", "paused": self.paused, "voice": self.voice})
                    status = asyncio.create_task(self.status_loop())
                    try:
                        async for data in ws:
                            if isinstance(data, bytes):
                                if self.vnc_writer:
                                    self.vnc_writer.write(data)
                                continue
                            try:
                                msg = json.loads(data)
                            except ValueError:
                                continue
                            await self.handle(msg)
                    finally:
                        status.cancel()
                        await self.vnc_close()
                        self.ws = None
            except InvalidStatus as e:
                code = e.response.status_code
                log.error("hub rejected connection: HTTP %s", code)
                if code in (401, 403):
                    delay = 60  # неправильний токен: не засипати хаб спробами
            except (OSError, ConnectionClosed) as e:
                log.warning("connection lost: %s", e)
            if self.stopping:
                break
            await asyncio.sleep(delay)
            delay = min(delay * 2, 30)


def main():
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s", stream=sys.stderr)
    hub = os.environ.get("HUB_GW", "")
    node_id = os.environ.get("NODE_ID", "")
    token = os.environ.pop("NODE_TOKEN", "")
    if not (hub and node_id and token):
        sys.exit("HUB_GW, NODE_ID and NODE_TOKEN are required")
    agent = Agent(hub, node_id, token)
    loop = asyncio.new_event_loop()
    for s in (signal.SIGTERM, signal.SIGINT):
        loop.add_signal_handler(s, lambda: setattr(agent, "stopping", True) or loop.create_task(agent.shutdown()))
    loop.run_until_complete(agent.run())


if __name__ == "__main__":
    main()
