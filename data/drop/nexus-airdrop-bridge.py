#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
#
# NEXUS Drop: AirDrop bridge.
#
# This small helper lets NEXUS (MIT) use OpenDrop (GPL-3.0, maintained fork
# https://github.com/Joss943/opendrop, version 0.16 or newer) for AirDrop. Because it
# imports OpenDrop, this one file is licensed GPL-3.0-or-later; NEXUS only talks to it
# over stdin/stdout, one JSON object per line.
#
# It never accepts a transfer on its own: OpenDrop's auto-accept is off, so every
# incoming /Ask waits for a "decide" command from NEXUS (and is declined after 60 s).
# Received files land in --receive-dir, a private staging folder; NEXUS checks them
# and moves them to the user's download folder.
#
# Commands (stdin):  {"cmd": "start_receiving"} {"cmd": "stop_receiving"}
#                    {"cmd": "start_discovery"} {"cmd": "stop_discovery"}
#                    {"cmd": "send", "peer": ID, "paths": [...]}
#                    {"cmd": "decide", "id": ID, "accept": true|false}
#                    {"cmd": "state"} {"cmd": "quit"}
# Events (stdout):   {"event": NAME, "data": {...}} as published by opendrop.engine,
#                    plus {"event": "ready"} and {"event": "fatal", "data": {"message": ...}}.

import argparse
import json
import os
import sys
import threading


def emit(event, data=None):
    line = json.dumps({"event": event, "data": data if data is not None else {}}, default=str)
    sys.stdout.write(line + "\n")
    sys.stdout.flush()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--interface", default="awdl0")
    p.add_argument("--name", default=None)
    p.add_argument("--receive-dir", required=True)
    p.add_argument("--config-dir", default=None)
    p.add_argument("--max-size", type=int, default=None)
    args = p.parse_args()

    try:
        from opendrop.config import AirDropConfig
        from opendrop.engine import Engine
    except Exception as e:  # pylint: disable=broad-except
        emit("fatal", {"message": f"OpenDrop 0.16 or newer is not installed: {e}"})
        return 2

    os.makedirs(args.receive_dir, mode=0o700, exist_ok=True)
    kwargs = dict(
        computer_name=args.name or None,
        computer_model="NEXUS",
        interface=args.interface,
        receive_dir=args.receive_dir,
        max_upload_size=args.max_size,
        save_links=False,
    )
    if args.config_dir:
        kwargs["airdrop_dir"] = args.config_dir
    try:
        config = AirDropConfig(**kwargs)
        engine = Engine(config)
    except Exception as e:  # pylint: disable=broad-except
        emit("fatal", {"message": str(e)})
        return 2
    engine.auto_accept = False

    events = engine.events.subscribe()

    def pump():
        while True:
            msg = events.get()
            emit(msg.get("event", ""), msg.get("data"))

    threading.Thread(target=pump, daemon=True).start()
    emit("ready", {"name": config.computer_name, "interface": config.interface})

    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        try:
            cmd = json.loads(raw)
        except ValueError:
            continue
        name = cmd.get("cmd")
        try:
            if name == "start_receiving":
                engine.start_receiving()
            elif name == "stop_receiving":
                engine.stop_receiving()
            elif name == "start_discovery":
                engine.start_discovery()
            elif name == "stop_discovery":
                engine.stop_discovery()
            elif name == "send":
                job = engine.send(cmd["peer"], paths=list(cmd.get("paths") or []))
                emit("send_started", {"ref": cmd.get("ref"), "job": job})
            elif name == "decide":
                engine.decide(cmd["id"], bool(cmd.get("accept")))
            elif name == "state":
                emit("state", engine.state())
            elif name == "quit":
                break
        except Exception as e:  # pylint: disable=broad-except
            emit("error", {"component": name, "message": str(e), "ref": cmd.get("ref")})

    engine.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
