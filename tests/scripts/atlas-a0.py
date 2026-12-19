"""Local A0 baseline: read-only routes, matched viewports and isolated native timings."""

import argparse
import base64
import contextlib
import functools
import http.server
import json
import os
from pathlib import Path
import re
import runpy
import statistics
import threading
import time

SMOKE = runpy.run_path(str(Path(__file__).with_name("atlas-r0.py")))
ROOT, Session, click = (SMOKE[key] for key in ("ROOT", "Session", "click"))
EXTRA = ("/accounts", "/journal")


def routes():
    router = (ROOT / "src/app/router/router.tsx").read_text()
    return re.findall(r'^  path: "(/[^"\n]*)",$', router, re.M)


def snapshot(session, out, name):
    if out:
        (out / f"{name}.png").write_bytes(base64.b64decode(session.call("GET", "/screenshot")))


def viewport(session):
    return session.js("return [innerWidth, innerHeight]")


def output(out, name, data):
    if out:
        (out / f"{name}.json").write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
    print(f"{name}: {json.dumps(data, ensure_ascii=False)}")


def route_walk(session, base, mode):
    observations = {}
    for index, route in enumerate(routes() + (list(EXTRA) if mode != "react" else [])):
        link = f"#{route}?projectId=a0%2Fprobe&filter=scope+a"
        # Reload React for each direct-entry sample, to avoid reading the prior
        # route's heading while its client-side navigation is still running.
        origin = f"{base}?a0={index}" if mode == "react" else base
        session.call("POST", "/url", {"url": origin + link})
        if mode != "react":
            session.wait(f"return document.querySelector('#route')?.textContent === {route!r}")
            assert session.js("return location.hash") == link
            assert session.js("return document.querySelector('#project').textContent") == "a0/probe"
        else:
            session.wait("return !!document.querySelector('main')?.textContent.trim()")
            assert session.js("return location.hash.split('?')[0]") == link.split('?')[0]
        observed = session.js("""
            const main = document.querySelector('main');
            const heading = main.querySelector('h1,h2')?.textContent.trim() || null;
            return { heading, notice: heading ? null : main.textContent.trim().slice(0, 180),
                section: main.querySelector('[data-atlas-section]')?.dataset.atlasSection || null,
                migrationPlaceholder: main.textContent.includes('This route has not been migrated.'),
                atlas: !!document.querySelector('.shell > .top'),
                actions: [...main.querySelectorAll('button')].filter(el => el.getClientRects().length)
                    .map(el => el.textContent.trim().replace(/\\s+/g, ' ')).filter(Boolean) };
        """)
        assert observed["atlas"] == (mode != "react"), (route, observed)
        if mode != "react":
            assert not observed["migrationPlaceholder"] and observed["heading"], (route, observed)
            if route != "/settings":
                section = {"/tools": "Agents & Tools", "/extensions": "Agents & Tools", "/automation": "Agents & Tools",
                    "/tasks": "Journal", "/journal": "Journal", "/accounts": "Accounts"}.get(route, "Desk")
                assert session.js("return document.querySelector('.top nav a[aria-current=page]')?.textContent") == section
            session.js("location.reload()")
            session.wait(f"return document.readyState === 'complete' && document.querySelector('#route')?.textContent === {route!r}")
            assert session.js("return location.hash") == link
            if route not in ("/", "/relay"):
                click(session, "#home")
                session.wait("return document.querySelector('#route')?.textContent === '/'")
                assert session.js("return location.hash") == "#/?projectId=a0%2Fprobe&filter=scope+a"
                session.js("history.back()")
                session.wait(f"return document.querySelector('#route')?.textContent === {route!r}")
        observations[route] = observed
    if mode != "react":
        # Force a fresh entry, not a Settings navigation from another candidate page.
        session.call("POST", "/url", {"url": base + "?a1=direct#/settings?projectId=a0%2Fprobe&filter=scope+a"})
        session.wait("return document.querySelector('#route')?.textContent === '/settings'")
        assert session.js("return document.querySelector('#settings-return').getAttribute('href')") == "#/?projectId=a0%2Fprobe&filter=scope+a"
        assert session.js("return !document.querySelector('#pairs') && document.querySelector('#scope-note').disabled")
        session.js("location.hash = '#/unknown-atlas-page'")
        session.wait("return document.querySelector('main h1')?.textContent === 'Page not found'")
    return observations


def open_project(session, name):
    click(session, "[aria-controls=projects]")
    session.wait(f"return Array.from(document.querySelectorAll('#projects a')).some(el => el.textContent === {name!r})")
    session.js(f"Array.from(document.querySelectorAll('#projects a')).find(el => el.textContent === {name!r}).click()")


def native_return(session, base, out):
    session.call("POST", "/url", {"url": base + "#/"})
    open_project(session, "Lumen fixture")
    click(session, "#pairs button")
    session.wait("return !document.querySelector('#inspect').disabled")
    snapshot(session, out, "desktop-desk")
    click(session, "#inspect")
    session.wait("return document.querySelector('#preview [role=status]')?.textContent.includes('2 planned')")
    click(session, "#preview button")
    session.wait("return document.querySelector('#preview').hidden && document.activeElement.id === 'inspect'")
    snapshot(session, out, "desktop-return")


def runnable_tree_memory(pid):
    """RSS and PSS of the app's surviving descendants, not driver/compositor RSS."""
    pending, visited, rss, pss, names = [pid], set(), 0, 0, []
    while pending:
        current = pending.pop()
        if current in visited:
            continue
        visited.add(current)
        proc = Path(f"/proc/{current}")
        try:
            rollup = (proc / "smaps_rollup").read_text()
            values = dict(re.findall(r"^(Rss|Pss):\s+(\d+) kB$", rollup, re.M))
            name = (proc / "comm").read_text().strip()
        except (FileNotFoundError, ProcessLookupError):
            if current == pid:
                raise
            continue
        names.append(name)
        rss += int(values["Rss"])
        pss += int(values["Pss"])
        for path in (proc / "task").glob("*/children"):
            try:
                pending.extend(map(int, path.read_text().split()))
            except (FileNotFoundError, ProcessLookupError):
                pass
    assert any(name.startswith("WebKit") for name in names), names
    return {"rssKiB": rss, "pssKiB": pss, "processes": sorted(names)}


def elapsed_dom(session, action):
    return session.call("POST", "/execute/async", {"args": [action], "script": """
        const [action, done] = arguments;
        const start = performance.now();
        const timeout = setTimeout(() => { observer.disconnect(); done(null); }, 8000);
        const ready = () => {
            if (!(action === 'switch'
                ? document.querySelector('#pairs')?.textContent.includes('No matched Pair.')
                : document.querySelector('#assistant-body')?.textContent.includes('latency fixture note'))) return;
            observer.disconnect(); clearTimeout(timeout);
            requestAnimationFrame(() => done(performance.now() - start));
        };
        const observer = new MutationObserver(ready);
        observer.observe(document.body, {subtree:true, childList:true, characterData:true});
        if (action === 'switch') {
            Array.from(document.querySelectorAll('#projects a')).find(el => el.textContent === 'Unpaired fixture').click();
        } else {
            const input = document.querySelector('#scope-note');
            input.value = 'latency fixture note'; input.dispatchEvent(new Event('input', {bubbles:true}));
            document.querySelector('#assistant-input button').click();
        }
    """})


def measure(driver, app, scratch, count):
    # Start the clock at exec, not at Python/tauri-driver startup. The readiness
    # observations are upper bounds that include WebDriver request/poll delays.
    marker = scratch / "atlas-launch.json"
    wrapper = scratch / "atlas-measure"
    wrapper.write_text(f"#!{os.path.realpath('/proc/self/exe')}\n"
        "import json, os, time\nfrom pathlib import Path\n"
        f"Path({str(marker)!r}).write_text(json.dumps([os.getpid(), time.monotonic_ns()]))\n"
        f"os.execv({str(app)!r}, [{str(app)!r}])\n")
    wrapper.chmod(0o700)
    samples = []
    for _ in range(count):
        marker.unlink(missing_ok=True)
        session = Session(driver, {"tauri:options": {"application": str(wrapper)}})
        try:
            pid, start = json.loads(marker.read_text())
            session.wait("return !!document.querySelector('[aria-controls=projects]')")
            shell = (time.monotonic_ns() - start) / 1e6
            open_project(session, "Lumen fixture")
            session.wait("return !!document.querySelector('#pairs button')")
            pair = (time.monotonic_ns() - start) / 1e6
            time.sleep(2)
            memory = runnable_tree_memory(pid)
            click(session, "#pairs button")
            note = elapsed_dom(session, "note")
            click(session, "[aria-controls=projects]")
            switch = elapsed_dom(session, "switch")
            assert note is not None and switch is not None
            samples.append({"shellUpperMs": shell, "registeredPairUpperMs": pair,
                "noteInputToFrameMs": note, "projectSwitchToFrameMs": switch, **memory,
                "viewport": viewport(session)})
        finally:
            session.call("DELETE", "")
    medians = {key: statistics.median(sample[key] for sample in samples) for key in samples[0] if key not in ("processes", "viewport")}
    return {"samples": samples, "median": medians}


def native(args):
    scratch = Path(os.environ["ATLAS_TEST_ROOT"])
    session = Session(args.driver, {"tauri:options": {"application": str(args.desktop)}})
    try:
        session.wait("return !!document.querySelector('#host-status')")
        base = session.js("return location.href.split('#')[0]")
        assert base.startswith(("tauri://localhost", "http://tauri.localhost")), base
        observed = route_walk(session, base, "desktop")
        native_return(session, base, args.out)
        output(args.out, "desktop-routes", {"viewport": viewport(session), "routes": observed})
    finally:
        session.call("DELETE", "")
    output(args.out, "native-perf", measure(args.driver, args.desktop, scratch, args.samples))


@contextlib.contextmanager
def serve_directory(root):
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=root)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/"
        finally:
            server.shutdown()
            worker.join()


def reference_walk(session, out):
    def actions(selector):
        return session.js(f"return Array.from(document.querySelectorAll({selector!r})).filter(el => el.getClientRects().length).map(el => [el.dataset.act, el.dataset.arg || null])")

    session.call("POST", "/url", {"url": (ROOT / ".docs-private/vibehub-atlas.html").as_uri()})
    session.wait("return !!document.querySelector('.ticket')")
    snapshot(session, out, "reference-desk")
    observed = {"desk": actions("main button[data-act], aside button[data-act]")}
    for tab in ("logTab", "toolsTab", "accountsTab"):
        click(session, f"#{tab}")
        session.wait(f"return document.querySelector('#{tab}').getAttribute('aria-current') === 'page'")
        observed[tab] = actions("main button[data-act], aside button[data-act]")
    click(session, "#deskTab")
    for key in ("finder", "env", "projects", "projectCheck"):
        click(session, f'[data-act="{key}"]')
        session.wait("return document.querySelector('#dialog').open")
        observed[key] = {"title": session.js("return document.querySelector('#dialogTitle').textContent"),
            "actions": actions("#dialog button[data-act]")}
        if key == "finder":
            snapshot(session, out, "reference-finder")
        click(session, '#dialog [data-act="close"]')
        session.wait("return !document.querySelector('#dialog').open")
    return observed


def browser(args):
    options = {"args": ["--headless", "--lang=en-US"]}
    if binary := os.environ.get("CHROME_BINARY"):
        options["binary"] = binary
    session = Session(args.driver, {"browserName": "chrome", "goog:chromeOptions": options})
    try:
        width, height = args.viewport
        session.call("POST", "/goog/cdp/execute", {"cmd": "Emulation.setDeviceMetricsOverride",
            "params": {"width": width, "height": height, "deviceScaleFactor": 1, "mobile": False}})
        assert viewport(session) == [width, height]
        session.call("POST", "/goog/cdp/execute", {"cmd": "Emulation.setEmulatedMedia",
            "params": {"features": [{"name": "prefers-color-scheme", "value": "light"}]}})
        # Private reference is opened locally, never served or bundled.
        output(args.out, "reference-entries", reference_walk(session, args.out))
        for mode, directory in [("react", ROOT / "src-tauri/dist"), ("browser", ROOT / "crates/vibehub-ui/dist")]:
            with serve_directory(directory) as base:
                observed = route_walk(session, base, mode)
                session.call("POST", "/url", {"url": base + "#/"})
                if mode == "browser":
                    open_project(session, "Lumen")
                    click(session, "#pairs button")
                    snapshot(session, args.out, "browser-desk")
                    click(session, "#inspect")
                    session.wait("return document.querySelector('#preview [role=status]')?.textContent.includes('2 planned')")
                    click(session, "#preview button")
                    session.wait("return document.querySelector('#preview').hidden && document.activeElement.id === 'inspect'")
                    snapshot(session, args.out, "browser-return")
                else:
                    session.wait("return !!document.querySelector('.relay-context select')")
                    snapshot(session, args.out, "react-desk")
                output(args.out, f"{mode}-routes", {"viewport": viewport(session), "routes": observed})
    finally:
        session.call("DELETE", "")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", required=True, help="local WebDriver origin")
    parser.add_argument("--desktop", type=Path, help="use only via verify-atlas-desktop.sh --measure")
    parser.add_argument("--samples", type=int, default=5)
    parser.add_argument("--viewport", type=int, nargs=2, default=[1280, 800])
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    args.driver = args.driver.rstrip("/")
    if args.samples < 1:
        parser.error("at least one native sample is required")
    if args.desktop and os.environ.get("ATLAS_TEST_MODE") != "measure":
        parser.error("desktop measurement must be isolated by verify-atlas-desktop.sh --measure")
    if args.out:
        args.out.mkdir(parents=True, exist_ok=True)
    (native if args.desktop else browser)(args)


if __name__ == "__main__":
    main()
