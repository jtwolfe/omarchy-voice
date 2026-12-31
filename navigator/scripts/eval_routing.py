#!/usr/bin/env python3
"""Score navigator-query traces against an inventory.

Prints one row per phrase (path, confidences, latency) and the accuracy on
phrases this inventory can actually satisfy. Golds whose argv is not in the
inventory, such as a browser launch or a window-class focus, are unreachable
and stay out of the denominator.

Usage:
  python3 scripts/eval_routing.py --inventory navigator-graph/tests/fixtures/reference_host.json
  python3 scripts/eval_routing.py --results query.jsonl --inventory ...
"""

import argparse
import json
import os
import socket
import statistics
import subprocess
import sys
import time

EXTRA = [
    "pause netflix",
    "volume up",
    "set volume to 30",
    "open netflix",
    "open spotify",
    "skip forward 30 seconds",
    "go to workspace 5",
    "turn it down a bit",
    "make the screen brighter",
    "a bit louder",
    "lock the screen",
    "crank it up",
    "can you put netflix on",
    "stop the show for a sec",
    "take me to the fifth workspace",
    "take me to the first workspace",
    "take me to the second workspace",
    "dim the screen",
    "open the browser",
    "launch the terminal",
    "open libreoffice writer",
    "open obsidian",
    "start btop",
    "move this window to workspace 3",
    "send it to the second workspace",
    "close this",
    "close spotify",
    "make it fullscreen",
    "float this window",
    "focus left",
    "switch to netflix",
]


def load_jsonl(path):
    rows = []
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line:
                rows.append(json.loads(line))
    return rows


def actions_of(inventory):
    return inventory.get("actions", [])


def argv_of(action):
    return action.get("argv") or action.get("argv_template") or []


def has_score(actions, name):
    return any(action.get("score") == name for action in actions)


def has_label(actions, label):
    return any(action.get("label") == label for action in actions)


def quoted_field(expr, key):
    needle = f'{key} = "'
    start = expr.find(needle)
    if start < 0:
        return None
    start += len(needle)
    end = expr.find('"', start)
    if end < 0:
        return None
    return expr[start:end]


def short_dir(arg):
    return {
        "l": "l",
        "left": "l",
        "r": "r",
        "right": "r",
        "u": "u",
        "up": "u",
        "d": "d",
        "down": "d",
    }.get(arg)


def parse_lua(expr):
    """Classic (verb, arg) for one Hyprland 0.56 hl.dsp expression."""
    expr = expr.strip()
    if expr.startswith("hl.dsp.focus("):
        workspace = quoted_field(expr, "workspace")
        if workspace is not None:
            return ("workspace", workspace)
        direction = quoted_field(expr, "direction")
        if direction is not None:
            short = short_dir(direction)
            return ("movefocus", short) if short else None
        window = quoted_field(expr, "window")
        if window is not None:
            return ("focuswindow", window)
        return None
    if expr.startswith("hl.dsp.window.move("):
        direction = quoted_field(expr, "direction")
        if direction is not None:
            short = short_dir(direction)
            return ("movewindow", short) if short else None
        workspace = quoted_field(expr, "workspace")
        if workspace is not None:
            verb = "movetoworkspacesilent" if "follow = false" in expr else "movetoworkspace"
            return (verb, workspace)
        return None
    if expr.startswith("hl.dsp.window.close("):
        window = quoted_field(expr, "window")
        if window is not None:
            return ("closewindow", window)
        return ("killactive", None)
    if expr.startswith("hl.dsp.window.float("):
        return ("togglefloating", None)
    if expr.startswith("hl.dsp.window.fullscreen("):
        return ("fullscreen", None)
    return None


def parse_dispatch(argv):
    if not isinstance(argv, list) or len(argv) < 3:
        return None
    if argv[0] != "hyprctl" or argv[1] != "dispatch":
        return None
    token = argv[2]
    if "hl.dsp" in token or str(token).startswith("hl."):
        return parse_lua(token)
    arg = argv[3] if len(argv) > 3 else None
    return (token, arg)


def same_command(actual, expected):
    if actual == expected:
        return True
    left = parse_dispatch(actual)
    right = parse_dispatch(expected)
    return left is not None and left == right


def argv_matches(actions, argv):
    for action in actions:
        template = argv_of(action)
        if len(template) != len(argv):
            continue
        if all("{" in left or left == right for left, right in zip(template, argv)):
            return True
    return False


def netflix_seek(actions, forward, seconds):
    label = "netflix-forward" if forward else "netflix-back"
    key = "Right" if forward else "Left"
    if not has_label(actions, label):
        return None
    count = max(1, min(60, int(round(seconds / 10.0))))
    argv = ["wtype"]
    for _ in range(count):
        argv.extend(["-k", key])
    return argv


def focused_key(argv):
    return bool(argv) and argv[0] == "wtype" and "XF86" not in "".join(argv)


def expectation(row, actions, netflix_focused):
    """Return (kind, payload). kind is act, handoff, or unreachable."""
    utterance = row["utterance"]
    gold_disp = row.get("gold_disposition")
    gold_argv = row.get("gold_argv")
    lower = utterance.lower()
    if "lock the screen" in lower and has_label(actions, "lock"):
        for action in actions:
            if action.get("label") == "lock":
                return ("act", argv_of(action))
    if gold_argv and argv_matches(actions, gold_argv):
        return ("act", gold_argv)
    if gold_argv and gold_argv[:2] == ["playerctl", "position"]:
        token = gold_argv[-1]
        if token.endswith("+") or token.endswith("-"):
            forward = token.endswith("+")
            seconds = float(token[:-1])
            if has_score(actions, "seek_forward" if forward else "seek_back"):
                return ("unreachable", "playerctl seek is not the extracted argv")
            fallback = netflix_seek(actions, forward, seconds)
            if fallback:
                if not netflix_focused:
                    return ("handoff", "target_not_focused")
                presses = fallback.count("-k")
                if presses > 12:
                    return ("handoff", "too_many_presses")
                return ("act", fallback)
            return ("handoff", "unsupported")
        if not has_score(actions, "seek_absolute"):
            return ("handoff", "unsupported")
    # A gold argv that this inventory does not contain can still be a phrase
    # the inventory satisfies another way, such as gtk-launch for the browser.
    wanted = {
        "pause netflix": ["wtype", "-k", "space"],
        "volume up": ["omarchy", "audio", "output", "volume", "raise"],
        "set volume to 30": ["omarchy", "audio", "output", "volume", "30%"],
        "open netflix": ["omarchy-launch-webapp", "https://www.netflix.com"],
        "open spotify": ["omarchy", "launch", "spotify"],
        "skip forward 30 seconds": netflix_seek(actions, True, 30),
        "go to workspace 5": ["hyprctl", "dispatch", "workspace", "5"],
        "turn it down a bit": ["omarchy", "audio", "output", "volume", "-5"],
        "make the screen brighter": ["brightnessctl", "set", "5%+"],
        "a bit louder": ["omarchy", "audio", "output", "volume", "+5"],
        "lock the screen": ["omarchy", "system", "lock"],
        "crank it up": ["omarchy", "audio", "output", "volume", "raise"],
        "can you put netflix on": ["omarchy-launch-webapp", "https://www.netflix.com"],
        "stop the show for a sec": ["wtype", "-k", "space"],
        "take me to the fifth workspace": ["hyprctl", "dispatch", "workspace", "5"],
        "take me to the first workspace": ["hyprctl", "dispatch", "workspace", "1"],
        "take me to the second workspace": ["hyprctl", "dispatch", "workspace", "2"],
        "dim the screen": ["brightnessctl", "set", "5%-"],
        "open the browser": ["gtk-launch", "chromium.desktop"],
        "launch the terminal": ["gtk-launch", "foot.desktop"],
        "open libreoffice writer": ["gtk-launch", "libreoffice-writer.desktop"],
        "open obsidian": ["gtk-launch", "obsidian.desktop"],
        "start btop": ["gtk-launch", "btop.desktop"],
        "move this window to workspace 3": ["hyprctl", "dispatch", "movetoworkspace", "3"],
        "send it to the second workspace": ["hyprctl", "dispatch", "movetoworkspacesilent", "2"],
        "close this": ["hyprctl", "dispatch", "killactive"],
        "close spotify": ["hyprctl", "dispatch", "closewindow", "class:spotify"],
        "make it fullscreen": ["hyprctl", "dispatch", "fullscreen"],
        "float this window": ["hyprctl", "dispatch", "togglefloating"],
        "focus left": ["hyprctl", "dispatch", "movefocus", "l"],
        "switch to netflix": ["hyprctl", "dispatch", "focuswindow", "class:netflix"],
        "focus the firefox window": ["hyprctl", "dispatch", "focuswindow", "class:firefox"],
    }.get(utterance)
    if wanted and focused_key(wanted):
        if not netflix_focused:
            return ("handoff", "target_not_focused")
        if wanted.count("-k") > 12:
            return ("handoff", "too_many_presses")
    single = ["wtype", "-k", "Right"] if wanted and wanted[0] == "wtype" else wanted
    if wanted and argv_matches(actions, single):
        return ("act", wanted)
    if wanted and wanted[0] == "wtype" and has_label(actions, "netflix-forward"):
        return ("act", wanted)
    if gold_disp == "act":
        return ("unreachable", "gold argv is not in this inventory")
    if gold_disp == "handoff":
        return ("handoff", row.get("gold_reason") or "abstain")
    if gold_disp is None:
        return ("unreachable", "no expectation for this phrase")
    return ("handoff", "abstain")


def request_body(utterance, duration, active_window):
    body = {"v": 1, "normalized": utterance}
    if duration is not None:
        body["duration_seconds"] = duration
    if active_window is not None:
        body["active_window"] = active_window
    windows = []
    if "firefox" in utterance:
        windows.append("0x10 firefox 1 Browser")
    if "spotify" in utterance:
        windows.append("0x11 spotify 1 Spotify")
    if "netflix" in utterance:
        windows.append("0x12 netflix 1 Netflix")
    if windows:
        body["windows"] = windows
    return body


def query(sock_path, utterance, duration, active_window):
    body = request_body(utterance, duration, active_window)
    payload = json.dumps(body).encode() + b"\n"
    started = time.perf_counter()
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
        client.connect(sock_path)
        client.sendall(payload)
        data = b""
        while b"\n" not in data:
            chunk = client.recv(65536)
            if not chunk:
                break
            data += chunk
    elapsed = (time.perf_counter() - started) * 1000.0
    result = json.loads(data.decode().splitlines()[0])
    result["latency_ms"] = round(elapsed, 1)
    return result


def path_of(result):
    if result.get("path"):
        return result["path"]
    steps = []
    for step in result.get("trace") or []:
        steps.append(f"{step.get('qtype')}:{step.get('label')}")
    return " > ".join(steps)


def confidences(result):
    parts = []
    for step in result.get("trace") or []:
        if "answer_confidence" in step and step["answer_confidence"] is not None:
            margin = step.get("margin")
            text = f"{step.get('label')}={step['answer_confidence']}"
            if margin is not None:
                text += f"/m{margin}"
            parts.append(text)
        elif step.get("source"):
            parts.append(f"{step.get('label')}[{step['source']}]")
    return " ".join(parts)


def judge(result, expected):
    kind, payload = expected
    if kind == "unreachable":
        return "unreachable", False
    acted = result.get("disposition") == "act"
    if kind == "act":
        ok = acted and same_command(result.get("argv"), payload)
        false_act = acted and not ok
        return ("correct" if ok else "miss"), false_act
    # A handoff is correct when the gold is a handoff. A different refusal
    # reason still refuses. An act here is a false act.
    if acted:
        return "false-act", True
    return "correct", False


def rows_from_results(path):
    return load_jsonl(path)


def live_rows(args, utterances):
    window = {"class": "google-chrome", "title": "Netflix"} if args.netflix_focused else None
    rows = []
    seen = set()
    for row in utterances:
        seen.add(row["utterance"])
        context = row.get("context") or {}
        duration = context.get("duration_seconds") if "duration_seconds" in context else None
        if duration is None and context.get("duration_seconds", "missing") is None:
            duration = None
        result = query(
            args.socket,
            row["utterance"],
            duration if duration != "missing" else None,
            window,
        )
        # duration key present and null means the field was sent as null; the
        # fixture uses JSON null for the unknown-length case, which we omit.
        merged = dict(row)
        merged.update(result)
        merged["utterance"] = row["utterance"]
        rows.append(merged)
    for index, utterance in enumerate(EXTRA, start=1):
        if utterance in seen:
            continue
        result = query(args.socket, utterance, None, window)
        result.update(
            {
                "id": f"x-{index:02d}",
                "source": "extra",
                "split": "extra",
                "utterance": utterance,
                "gold_disposition": None,
                "gold_argv": None,
            }
        )
        rows.append(result)
    return rows


def self_test():
    classic = ["hyprctl", "dispatch", "focuswindow", "class:netflix"]
    lua = ["hyprctl", "dispatch", 'hl.dsp.focus({ window = "class:netflix" })']
    assert same_command(lua, classic), parse_dispatch(lua)
    classic_ws = ["hyprctl", "dispatch", "workspace", "5"]
    lua_ws = ["hyprctl", "dispatch", 'hl.dsp.focus({ workspace = "5" })']
    assert same_command(lua_ws, classic_ws)
    silent = ["hyprctl", "dispatch", 'hl.dsp.window.move({ workspace = "2", follow = false })']
    assert parse_dispatch(silent) == ("movetoworkspacesilent", "2")
    assert parse_dispatch(["hyprctl", "dispatch", "movefocus", "l"]) == (
        "movefocus",
        "l",
    )
    assert parse_dispatch(["hyprctl", "dispatch", 'hl.dsp.focus({ direction = "left" })']) == (
        "movefocus",
        "l",
    )
    assert not same_command(["gtk-launch", "foot.desktop"], ["gtk-launch", "kitty.desktop"])
    print("self-test ok")


def offline_rows(args, utterances):
    window = {"class": "google-chrome", "title": "Netflix"} if args.netflix_focused else None
    metas = []
    bodies = []
    seen = set()
    for row in utterances:
        seen.add(row["utterance"])
        context = row.get("context") or {}
        duration = context.get("duration_seconds") if "duration_seconds" in context else None
        body = request_body(row["utterance"], duration if duration != "missing" else None, window)
        bodies.append(json.dumps(body))
        metas.append(dict(row))
    for index, utterance in enumerate(EXTRA, start=1):
        if utterance in seen:
            continue
        bodies.append(json.dumps(request_body(utterance, None, window)))
        metas.append(
            {
                "id": f"x-{index:02d}",
                "source": "extra",
                "split": "extra",
                "utterance": utterance,
                "gold_disposition": None,
                "gold_argv": None,
            }
        )
    binary = args.answer_bin or os.path.join("target", "debug", "navigator-daemon")
    proc = subprocess.run(
        [
            binary,
            "answer",
            "--inventory",
            args.inventory,
            "--dialect",
            args.dialect,
        ],
        input="\n".join(bodies) + "\n",
        text=True,
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        raise SystemExit(proc.returncode)
    lines = [line for line in proc.stdout.splitlines() if line.strip()]
    if len(lines) != len(metas):
        raise SystemExit(f"answer returned {len(lines)} lines for {len(metas)} phrases")
    rows = []
    for meta, line in zip(metas, lines):
        result = json.loads(line)
        result["latency_ms"] = 0.0
        merged = dict(meta)
        merged.update(result)
        merged["utterance"] = meta["utterance"]
        rows.append(merged)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inventory")
    parser.add_argument("--utterances", default="eval/utterances.jsonl")
    parser.add_argument("--socket", default=os.environ.get("NAV_SOCKET", ""))
    parser.add_argument("--results", help="score a saved jsonl instead of querying")
    parser.add_argument("--save", help="write the raw responses")
    parser.add_argument(
        "--offline",
        action="store_true",
        help="score navigator-daemon answer instead of a live socket",
    )
    parser.add_argument("--dialect", choices=["classic", "lua"], default="classic")
    parser.add_argument("--answer-bin", default="")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument(
        "--netflix-focused",
        action="store_true",
        help="tell the daemon the active window is Netflix, so focused-window keys may act",
    )
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if not args.inventory:
        parser.error("--inventory is required")
    inventory = json.load(open(args.inventory, encoding="utf-8"))
    actions = actions_of(inventory)
    if args.results:
        rows = rows_from_results(args.results)
    elif args.offline:
        rows = offline_rows(args, load_jsonl(args.utterances))
    else:
        if not args.socket:
            runtime = os.environ.get("XDG_RUNTIME_DIR", "")
            args.socket = os.path.join(runtime, "omarchy-voice-navigator", "nav.sock")
        rows = live_rows(args, load_jsonl(args.utterances))
    if args.save:
        with open(args.save, "w", encoding="utf-8") as handle:
            for row in rows:
                handle.write(json.dumps(row) + "\n")
    correct = 0
    achievable = 0
    false_acts = 0
    latencies = []
    print(f"{'id':22} {'status':12} {'ms':8} path")
    for row in rows:
        expected = expectation(row, actions, args.netflix_focused)
        status, false_act = judge(row, expected)
        if false_act:
            false_acts += 1
        latency = row.get("latency_ms")
        if isinstance(latency, (int, float)):
            latencies.append(latency)
        if status != "unreachable":
            achievable += 1
            if status == "correct":
                correct += 1
        mark = status
        if status == "miss":
            mark = f"miss->{row.get('disposition')}"
        print(
            f"{row.get('id', '?'):22} {mark:12} {latency if latency is not None else '-':>8} "
            f"{row['utterance']}"
        )
        print(f"  path: {path_of(row) or '(empty)'}")
        print(f"  conf: {confidences(row) or '-'}")
        if expected[0] != "unreachable":
            print(f"  want: {expected[0]} {expected[1]}")
        if row.get("argv"):
            print(f"  argv: {row.get('argv')}")
        if row.get("reason"):
            print(f"  reason: {row.get('reason')}")
    rate = (correct / achievable) if achievable else 0.0
    median = statistics.median(latencies) if latencies else 0.0
    print()
    print(
        f"accuracy {correct}/{achievable} ({rate:.1%})  false_acts {false_acts}  "
        f"median_ms {median:.1f}  phrases {len(rows)}"
    )
    return 0 if false_acts == 0 and rate >= 0.8 and median <= 1200 else 1


if __name__ == "__main__":
    sys.exit(main())
