"""Atlas host and read-boundary smoke (ChromeDriver or tauri-driver)."""

import argparse
import base64
import contextlib
import functools
import http.server
import json
import os
import runpy
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LINK = "#/relay?projectId=r0%2Ffixture&filter=a+b"


class Session:
    def __init__(self, driver, capabilities):
        self.driver = driver
        session = self.call("POST", "/session", {"capabilities": {"alwaysMatch": capabilities}})
        self.driver += "/session/" + session["sessionId"]

    def call(self, method, path, data=None):
        request = urllib.request.Request(
            self.driver + path,
            data=None if data is None else json.dumps(data).encode(),
            headers={"Content-Type": "application/json"},
            method=method,
        )
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                return json.load(response)["value"]
        except urllib.error.HTTPError as error:
            with error:
                if method != "POST" or path != "/session":
                    raise
                try:
                    detail = json.loads(error.read(16_384))["value"]["message"]
                except (ValueError, KeyError, TypeError):
                    detail = "WebDriver did not return a session error message"
            raise RuntimeError(f"WebDriver session creation failed (HTTP {error.code}): {detail}") from error

    def js(self, script):
        return self.call("POST", "/execute/sync", {"script": script, "args": []})

    def wait(self, script):
        for _ in range(100):
            if self.js(script):
                return
            time.sleep(0.1)
        raise AssertionError("Condition did not become true: " + script)


def exercise_desk(session, desktop_fixture=False):
    unexcluded = desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'exclude'
    session.wait("return !!document.querySelector('.ticket')")
    settings_roundtrip(session, theme="dark")

    session.js("window.dispatchEvent(new KeyboardEvent('keydown', { key:'k', ctrlKey:true }));")
    session.wait("return document.querySelector('dialog[open] #panel-title')?.textContent === 'Find an action'")
    session.js("const search = document.querySelector('#finder-query'); search.value = 'not a candidate action'; search.dispatchEvent(new Event('input', {bubbles:true}));")
    session.wait("return !document.querySelector('dialog [role=status]').hidden")
    session.js("document.querySelector('dialog form button').click()")
    session.js("document.querySelector('.zone').click()")
    session.wait("return document.querySelector('dialog[open] #panel-title')?.textContent === 'Private'")
    session.js("document.querySelector('dialog form button').click()")
    session.wait("return document.activeElement === document.querySelector('.zone')")

    session.js("document.querySelector('[aria-controls=projects]').click()")
    session.wait("return !document.querySelector('#projects').hidden")
    pick_project(session, None if desktop_fixture else 'lumen', opened=True)
    session.wait("return !!document.querySelector('#pairs button')")
    assert session.js("return document.querySelector('#inspect').disabled")
    session.js("document.querySelector('#pairs button').click()")
    session.wait("return !document.querySelector('#inspect').disabled")
    assert session.js("return !!document.querySelector('#pairs [aria-pressed=true]')")
    settings_roundtrip(session, theme="light", via_finder=True)
    session.wait("return !document.querySelector('#inspect').disabled")
    session.js("document.querySelector('#inspect').click()")
    count = 3 if unexcluded else 2
    session.wait(f"return !document.querySelector('#preview').hidden && document.querySelector('#preview [role=status]').textContent.includes('{count} planned · 0 conflicts')")
    session.wait("return document.activeElement.id === 'review-title'")
    expected = ["theme.txt", "usage.md"] if desktop_fixture else ["docs/usage.md", "src/theme.css"]
    if unexcluded:
        expected.insert(0, 'scratch/notes.txt')
    actual = session.js("return Array.from(document.querySelectorAll('#preview [aria-label=\"Planned files\"] .planned-path'), li => li.textContent)")
    assert sorted(actual) == expected, actual
    session.js("document.querySelector('#preview button').click()")
    session.wait("return document.querySelector('#preview').hidden && document.activeElement.id === 'inspect'")
    assert session.js("return !document.querySelector('#preview [aria-label=\"Planned files\"]')")
    if not desktop_fixture:
        adopt_brief(session, fixture=None)
        session.js("document.querySelector('#scope-note').value = 'private fixture note'; document.querySelector('#scope-note').dispatchEvent(new Event('input', { bubbles:true }));")
        session.js("document.querySelector('#assistant-input button').click()")
        session.wait("return document.querySelector('#assistant-body').textContent.includes('private fixture note')")
        session.js("document.querySelector('[aria-controls=projects]').click(); document.querySelector('#projects a[href*=\"projectId=orbit\"]').click()")
        session.wait("return document.querySelector('#project').textContent === 'orbit'")
        assert session.js("return !document.querySelector('#assistant-body').textContent.includes('private fixture note')")
        assert session.js("return !document.querySelector('#handoff-draft, #handoff-suggestion')")


def click(session, selector):
    session.wait(f"const el = document.querySelector({selector!r}); return !!el && !el.disabled && el.getClientRects().length > 0;")
    session.js(f"document.querySelector({selector!r}).click()")


def settings_roundtrip(session, theme=None, via_finder=False):
    origin = session.js("return location.hash")
    query = origin[origin.index('?'):] if '?' in origin else ''
    pair = session.js("return document.querySelector('#pairs [aria-pressed=true]')?.textContent || null")
    if via_finder:
        session.js("window.dispatchEvent(new KeyboardEvent('keydown', {key:'k', ctrlKey:true}));")
        session.wait("return document.activeElement.id === 'finder-query'")
        session.js("const s = document.activeElement; s.value = 'environment'; s.dispatchEvent(new Event('input', {bubbles:true}));")
        click(session, 'dialog li:not([hidden]) a[href^="#/settings"]')
    else:
        click(session, '[aria-label=Environment]')
    session.wait("return document.querySelector('#route').textContent === '/settings' && document.activeElement.textContent === 'Settings'")
    assert session.js("return location.hash") == '#/settings' + query
    assert session.js("return !document.querySelector('dialog').open && !document.querySelector('#handoff')")
    if theme:
        session.js(f"const t = document.querySelector('#theme'); t.value = {theme!r}; t.dispatchEvent(new Event('change')); ")
        session.wait(f"return document.documentElement.dataset.theme === {theme!r}")
    if via_finder and (directory := os.environ.get("ATLAS_TEST_SCREENSHOTS_DIR")):
        target = Path(directory)
        target.mkdir(parents=True, exist_ok=True)
        mode = 'desktop' if session.js('return !!window.__TAURI_INTERNALS__') else 'browser'
        (target / f'{mode}-settings.png').write_bytes(base64.b64decode(session.call('GET', '/screenshot')))
    click(session, '#settings-return')
    session.wait(f"return location.hash === {origin!r} && document.activeElement.textContent === 'Handoff desk'")
    assert session.js("return document.querySelector('#pairs [aria-pressed=true]')?.textContent || null") == pair
    if theme:
        assert session.js("return document.documentElement.dataset.theme") == theme


def pick_project(session, name, opened=False):
    if not opened:
        click(session, '[aria-controls=projects]')
    if name not in (None, 'Orbit fixture'):
        click(session, f'#projects a[href*="projectId={name}"]')
        return
    label = name or 'Lumen fixture'
    expression = f"Array.from(document.querySelectorAll('#projects a')).find(el => el.textContent === {label!r})"
    session.wait(f"return !!{expression}")
    session.js(f"{expression}.click()")


def select_fixture(session, name):
    pick_project(session, name)
    click(session, '#pairs button')


def adopt_brief(session, fixture, typed=False):
    def plans():
        return {path.relative_to(fixture): path.read_bytes() for path in
            (fixture / 'data/com.v-cli.vibehub.atlas/vr/plans').rglob('*') if path.is_file()} if fixture else None

    before = plans()
    if typed:
        assert session.js("""
            const input = document.querySelector('#scope-note');
            input.value = 'Prepare a handoff';
            input.dispatchEvent(new Event('input', {bubbles:true}));
            return [{isComposing:true}, {shiftKey:true}].every(options =>
                input.dispatchEvent(new KeyboardEvent('keydown',
                    {key:'Enter', bubbles:true, cancelable:true, ...options})));
        """)
        assert session.js("return !document.querySelector('#handoff-suggestion')")
        session.js("document.querySelector('#scope-note').dispatchEvent(new KeyboardEvent('keydown', {key:'Enter', bubbles:true, cancelable:true}));")
    else:
        click(session, '#suggest-handoff')
    session.wait("return !!document.querySelector('#handoff-suggestion') && !document.querySelector('#handoff-draft')")
    if typed:
        capture_review(session, fixture, 'assistant-suggestion')
    click(session, '#adopt-handoff')
    session.wait("return !!document.querySelector('#handoff-draft') && document.activeElement.id === 'open-handoff-draft'")
    assert session.js("return !document.querySelector('#confirm-copy') && document.querySelector('#preview').hidden")
    click(session, '#open-handoff-draft')
    session.wait("return document.activeElement.id === 'handoff-title'")
    assert plans() == before, 'Adopting a brief must not save a plan'


def capture_review(session, fixture, name, selector='#handoff-title'):
    if directory := os.environ.get("ATLAS_TEST_SCREENSHOTS_DIR"):
        target = Path(directory)
        target.mkdir(parents=True, exist_ok=True)
        mode = "desktop" if fixture else "browser"
        session.js(f"document.querySelector({selector!r})?.scrollIntoView()")
        (target / f"{mode}-{name}.png").write_bytes(base64.b64decode(session.call("GET", "/screenshot")))


def exercise_relocation(session, base, desktop_fixture=False):
    query = 'filter=a%20b&filter=%3F&pairId=ignored'
    session.call('POST', '/url', {'url': base + '?relocation=1#/relay?' + query})
    select_fixture(session, None if desktop_fixture else 'lumen')
    desk = session.js('return location.hash')
    click(session, '#open-project-center')
    center = session.js('return location.hash')

    def choose(label):
        session.wait(f"return [...(document.querySelector('#relocation-workspace')?.options || [])].some(o => o.textContent.startsWith({label!r}))")
        session.js(f"""
            const select = document.querySelector('#relocation-workspace');
            select.value = [...select.options].find(o => o.textContent.startsWith({label!r})).value;
            select.dispatchEvent(new Event('change', {{bubbles:true}}));
        """)
        click(session, '#relocation-prepare')

    click(session, '#relocation-open')
    for workspace, error in [('Out-of-scope fixture', 'inside the selected workspace'), ('Occupied workspace', 'already registered')]:
        choose(workspace)
        session.wait(f"return document.querySelector('#relocation-result')?.textContent.includes({error!r})")
        assert session.js("return !document.querySelector('#relocation-confirm')")
    choose('Relocation workspace')
    session.wait("return document.activeElement.id === 'relocation-review-title'")
    assert session.js("return document.querySelector('#relocation-before').textContent.endsWith('/workspace/private') && document.querySelector('#relocation-after').textContent.endsWith('/moved/private')")
    capture_review(session, desktop_fixture, 'relocation-review', '#relocation-review-title')
    click(session, '#relocation-cancel')
    session.wait("return document.activeElement.id === 'relocation-open' && !document.querySelector('#relocation-confirm')")
    click(session, '#relocation-open')
    choose('Relocation workspace')
    session.wait("return !!document.querySelector('#relocation-confirm')")
    click(session, '#catalog-return')
    session.wait(f"return location.hash === {desk!r} && !!document.querySelector('#pairs [aria-pressed=true]')")
    click(session, '#open-project-center')
    session.wait(f"return location.hash === {center!r} && !document.querySelector('#relocation-confirm')")
    click(session, '#relocation-open')
    choose('Relocation workspace')
    click(session, '#relocation-confirm')
    session.wait("return document.querySelector('#relocation-result')?.textContent.includes('location verified') && document.querySelector('#pair-diagnostics')?.textContent.includes('0 matched Pairs') && document.querySelector('#project-recorded-folder')?.textContent.endsWith('/moved/private')")
    assert session.js('return location.hash') == center
    capture_review(session, desktop_fixture, 'relocation-readback', '#relocation-result')
    click(session, '#catalog-return')
    session.wait(f"return location.hash === {desk!r} && document.querySelector('#pairs')?.textContent.includes('No matched Pair')")
    assert session.js("return document.querySelector('#inspect').disabled && !document.querySelector('#pairs [aria-pressed=true]')")
    if not desktop_fixture:
        pick_project(session, 'nova')
        click(session, '#open-project-center')
        click(session, '#relocation-open')
        choose('Relocation workspace')
        click(session, '#relocation-confirm')
        session.wait("return document.querySelector('#relocation-result')?.textContent.includes('could not be verified')")
        click(session, '#catalog-return')
        click(session, '#open-project-center')
        session.wait("return document.querySelector('#relocation-open')?.disabled && document.querySelector('#relocation-result')?.textContent.includes('could not be verified') && document.querySelector('#project-recorded-folder')?.textContent.endsWith('/moved/nova')")


def exercise_visibility(session, base, desktop_fixture=False):
    session.call('POST', '/url', {'url': base + '?visibility=1#/relay?filter=a%20b&filter=%3F&pairId=ignored'})
    select_fixture(session, None if desktop_fixture else 'lumen')
    name = 'Lumen fixture' if desktop_fixture else 'Lumen'
    click(session, '#open-project-center')
    old_hash = session.js('return location.hash')
    click(session, '#visibility-hide')
    click(session, '#visibility-cancel')
    assert session.js("return !document.querySelector('#visibility-confirm')")
    click(session, '#visibility-hide')
    session.wait("return !!document.querySelector('#visibility-confirm')")
    capture_review(session, desktop_fixture, 'visibility-hide-review', '#visibility-review-title')
    click(session, '#visibility-confirm')
    session.wait("return document.querySelector('#visibility-verified')?.textContent.includes('Project hidden') && document.querySelector('#route').textContent === '/projects'")
    assert session.js('return location.hash') == '#/projects?filter=a%20b&filter=%3F'
    assert session.js("return document.querySelector('#project').textContent === 'Not supplied'")
    session.wait("return !document.querySelector('#project-directory [role=status]')?.textContent.includes('Reading')")
    assert session.js(f"return ![...document.querySelectorAll('.catalog-list a')].some(el => el.textContent === {name!r})")
    session.js(f'location.hash = {old_hash!r}')
    session.wait("return document.querySelector('#project-diagnostics [role=alert]')?.textContent.includes('not available')")
    click(session, 'nav.catalog-nav a[href^="#/projects"]')
    click(session, '[data-catalog-hidden=true]')
    session.wait("return !!document.querySelector('[data-restore-project]')")
    assert session.js(f"return document.querySelector('.catalog-list').textContent.includes({name!r}) && !document.querySelector('.catalog-list a')")
    click(session, '[data-restore-project]')
    click(session, '#visibility-cancel')
    click(session, '[data-restore-project]')
    session.wait("return !!document.querySelector('#visibility-confirm')")
    capture_review(session, desktop_fixture, 'visibility-restore-review', '#visibility-review-title')
    click(session, '#visibility-confirm')
    session.wait("return document.querySelector('#visibility-verified')?.textContent.includes('Project restored') && document.querySelector('#project-directory > [role=status]')?.textContent.includes('No matching hidden')")
    # The stale deep link must not silently select the restored project.
    assert session.js("return !document.querySelector('.catalog-list button') && document.querySelector('#project').textContent === 'Not supplied'")
    click(session, '[data-catalog-hidden=false]')
    session.wait(f"return [...document.querySelectorAll('.catalog-list a')].some(el => el.textContent === {name!r})")
    click(session, '#catalog-return')
    session.wait("return document.querySelector('#route')?.textContent === '/relay'")
    assert session.js("return document.querySelector('#inspect').disabled && !document.querySelector('#pairs [aria-pressed=true]')")


def exercise_metadata(session, base, desktop_fixture=False):
    session.call('POST', '/url', {'url': base + '?metadata=1#/relay?filter=a%20b&filter=%3F'})
    select_fixture(session, None if desktop_fixture else 'lumen')
    original = 'Lumen fixture' if desktop_fixture else 'Lumen'
    pair = session.js("return document.querySelector('#pairs [aria-pressed=true]').textContent")
    click(session, '#open-project-center')
    origin = session.js('return location.hash')

    def edit(name):
        click(session, '#metadata-open')
        session.wait("return !!document.querySelector('#metadata-name')")
        session.js(f"""
            for (const [id, value] of [['metadata-name', {name!r}], ['metadata-labels', 'blue\\nreviewed']]) {{
                const el = document.getElementById(id);
                el.value = value; el.dispatchEvent(new Event('input', {{bubbles:true}}));
            }}
            const favorite = document.getElementById('metadata-favorite');
            favorite.checked = true; favorite.dispatchEvent(new Event('change', {{bubbles:true}}));
        """)
        click(session, '#metadata-prepare')
        session.wait("return !!document.querySelector('#metadata-confirm')")

    edit('Cancelled metadata')
    click(session, '#metadata-cancel')
    session.wait(f"return document.querySelector('#project-diagnostics h2')?.textContent === {original!r}")
    edit('Discarded metadata')
    click(session, 'nav.catalog-nav a[href^="#/pairs"]')
    session.wait("return !!document.querySelector('#pairs [aria-pressed=true]') && !document.querySelector('#metadata-confirm')")
    click(session, 'nav.catalog-nav a[href^="#/project-center"]')
    session.wait(f"return document.querySelector('#project-diagnostics h2')?.textContent === {original!r}")
    edit('Renamed Atlas fixture')
    capture_review(session, desktop_fixture, 'metadata-review', '#metadata-review-title')
    click(session, '#metadata-edit')
    session.wait("return document.querySelector('#metadata-name')?.value === 'Renamed Atlas fixture' && !document.querySelector('#metadata-confirm')")
    click(session, '#metadata-prepare')
    click(session, '#metadata-confirm')
    session.wait("return !!document.querySelector('#metadata-saved') && document.querySelector('#project-diagnostics h2')?.textContent === 'Renamed Atlas fixture'")
    assert session.js('return location.hash') == origin
    assert session.js("return document.querySelector('#project-diagnostics').textContent.includes('blue · reviewed') && document.querySelector('#project-diagnostics').textContent.includes('Favorite')")
    capture_review(session, desktop_fixture, 'metadata-readback', '#inventory-title')
    click(session, 'nav.catalog-nav a[href^="#/projects"]')
    session.wait("return [...document.querySelectorAll('.catalog-list li')].some(li => li.textContent.includes('Renamed Atlas fixture') && li.textContent.includes('blue · reviewed') && li.textContent.includes('Favorite'))")
    click(session, '#catalog-return')
    session.wait(f"return document.querySelector('#pairs [aria-pressed=true]')?.textContent === {pair!r}")
    session.wait("return document.querySelector('.picker')?.textContent.includes('Renamed Atlas fixture')")
    assert session.js("return !document.querySelector('#confirm-copy, #record-final')")
    if not desktop_fixture:
        pick_project(session, 'nova')
        click(session, '#open-project-center')
        edit('Nova readback uncertain')
        click(session, '#metadata-confirm')
        session.wait("return !!document.querySelector('#metadata-unknown')")
        assert session.js("return !document.querySelector('#metadata-open, #metadata-confirm, #metadata-saved')")
        click(session, 'nav.catalog-nav a[href^="#/pairs"]')
        click(session, 'nav.catalog-nav a[href^="#/project-center"]')
        session.wait("return !!document.querySelector('#metadata-unknown')")


def exercise_registration(session, base, desktop_fixture=False):
    prefix = '#/projects?filter=a%20b&filter=%3F'
    session.call('POST', '/url', {'url': base + '?registration=1' + prefix})

    def open_form():
        click(session, '#register-project')
        session.wait("return document.querySelector('#registration-workspace')?.options.length === 2")
        assert session.js("return !Array.from(document.querySelector('#registration-workspace').options).some(o => /Disabled|Offline/.test(o.textContent))")
        session.js("const el = document.querySelector('#registration-workspace'); el.selectedIndex = 1; el.dispatchEvent(new Event('change', {bubbles:true}));")

    def fill(name, folder):
        session.js(f"""
            for (const [id, value] of [['registration-name', {name!r}], ['registration-folder', {folder!r}]]) {{
                const el = document.getElementById(id);
                el.value = value; el.dispatchEvent(new Event('input', {{bubbles:true}}));
            }}
        """)
        click(session, '#registration-prepare')

    def rejected(folder, message):
        fill('Not registered', folder)
        session.wait(f"return document.querySelector('#registration-error')?.textContent.includes({message!r})")
        assert session.js("return !document.querySelector('#registration-confirm')")

    def search(name):
        session.js(f"const el = document.querySelector('#catalog-search'); el.value = {name!r}; el.dispatchEvent(new Event('input', {{bubbles:true}}));")
        click(session, '.catalog-search [type=submit]')

    open_form()
    rejected('gone', 'does not exist')
    rejected('private', 'already registered')
    rejected('../outside', 'relative child folder')
    if desktop_fixture:
        rejected('escape-link', 'outside the selected workspace')
    fill('Cancelled registration', 'another-ready')
    session.wait("return document.querySelector('#registration-reviewed-folder')?.textContent.endsWith('/another-ready')")
    click(session, '#registration-cancel')
    search('Cancelled registration')
    session.wait("return document.querySelector('#project-directory > [role=status]')?.textContent.includes('No matching')")

    open_form()
    fill('Unconfirmed registration', 'another-ready')
    session.wait("return !!document.querySelector('#registration-confirm')")
    click(session, '#catalog-return')
    session.wait("return document.querySelector('#route')?.textContent === '/'")
    click(session, '#open-projects')
    session.wait("return !!document.querySelector('#register-project') && !document.querySelector('#registration-confirm')")
    search('Unconfirmed registration')
    session.wait("return document.querySelector('#project-directory > [role=status]')?.textContent.includes('No matching')")

    open_form()
    fill('Imported Atlas fixture', 'import-ready')
    session.wait("return document.activeElement.id === 'registration-review-title' && document.querySelector('#registration-reviewed-folder').textContent.endsWith('/import-ready')")
    capture_review(session, desktop_fixture, 'registration-review', '#registration-review-title')
    click(session, '#registration-edit')
    session.wait("return document.querySelector('#registration-folder')?.value === 'import-ready' && !document.querySelector('#registration-confirm')")
    click(session, '#registration-prepare')
    click(session, '#registration-confirm')
    session.wait("return document.querySelector('#project-diagnostics h2')?.textContent === 'Imported Atlas fixture'")
    session.wait("return document.querySelector('#pair-diagnostics [role=status]')?.textContent.includes('0 matched Pairs')")
    assert session.js('return location.hash').startswith(prefix.replace('/projects', '/project-center') + '&projectId=')
    capture_review(session, desktop_fixture, 'registration-readback', '#inventory-title')
    click(session, 'nav.catalog-nav a[href^="#/projects"]')
    search('Imported Atlas fixture')
    session.wait("return document.querySelector('.catalog-list a')?.textContent === 'Imported Atlas fixture'")
    open_form()
    rejected('import-ready', 'already registered')
    click(session, '#registration-cancel')
    if desktop_fixture:
        return
    open_form()
    fill('Registration needs verification', 'unknown-result')
    click(session, '#registration-confirm')
    session.wait("return document.querySelector('#registration-unknown')?.textContent.includes('could not be verified')")
    assert session.js("return document.querySelector('#route').textContent === '/projects' && !document.querySelector('#register-project, #registration-confirm')")
    search('Registration needs verification')
    session.wait("return document.querySelector('.catalog-list a')?.textContent === 'Registration needs verification'")


def exercise_catalog(session, base, desktop_fixture=False):
    query = 'filter=a%20b&filter=%3F&pairId=lumen-alt-pair'
    session.call('POST', '/url', {'url': base + '?catalog=1#/relay?' + query})
    click(session, '#open-projects')
    session.wait("return document.querySelector('#project-directory [role=status]')?.textContent.includes('page 1')")
    if desktop_fixture:
        click(session, '#catalog-next')
        session.wait("return document.querySelector('#project-directory [role=status]')?.textContent.includes('page 2')")
        assert session.js("return !Array.from(document.querySelectorAll('.catalog-list a')).some(a => a.textContent === 'Lumen fixture')")
        click(session, '#catalog-prev')
        session.wait("return document.querySelector('#project-directory [role=status]')?.textContent.includes('page 1')")

    def search(value):
        session.js(f"const el = document.querySelector('#catalog-search'); el.value = {value!r}; el.dispatchEvent(new Event('input', {{bubbles:true}}));")
        click(session, '.catalog-search [type=submit]')

    def open_result(name):
        expr = f"Array.from(document.querySelectorAll('.catalog-list a')).find(a => a.textContent === {name!r})"
        session.wait(f'return !!{expr}')
        session.js(f'{expr}.click()')
        session.wait("return document.querySelector('#route')?.textContent === '/project-center'")

    search('Hidden fixture' if desktop_fixture else 'no matching fixture')
    session.wait("return document.querySelector('#project-directory [role=status]')?.textContent.includes('No matching registered projects')")
    search('LuMeN')
    lumen = 'Lumen fixture' if desktop_fixture else 'Lumen'
    session.wait(f"return Array.from(document.querySelectorAll('.catalog-list a')).some(a => a.textContent === {lumen!r})")
    capture_review(session, desktop_fixture, 'project-directory', '#directory-title')
    open_result(lumen)
    session.wait("return document.querySelector('#project-diagnostics [role=status]')?.textContent.includes('directory is available')")
    session.wait("return document.querySelector('#pair-diagnostics [role=status]')?.textContent.includes('2 matched Pairs')")
    assert session.js('return location.hash').startswith('#/project-center?' + query + '&projectId=')
    capture_review(session, desktop_fixture, 'project-center', '#inventory-title')
    click(session, 'nav.catalog-nav a[href^="#/projects"]')
    session.wait(f"return document.querySelector('#catalog-search')?.value === 'LuMeN' && document.activeElement.textContent === {lumen!r}")
    open_result(lumen)
    click(session, 'nav.catalog-nav a[href^="#/pairs"]')
    session.wait("return document.querySelectorAll('#pairs button').length === 2")
    assert session.js("return !document.querySelector('#pairs [aria-pressed=true]')"), 'An opaque pairId URL parameter must not select a Pair'
    name = 'lumen-alt' if desktop_fixture else 'Alternate local Pair'
    expr = f"Array.from(document.querySelectorAll('#pairs button')).find(b => b.textContent === {name!r})"
    session.js(f'{expr}.click()')
    session.wait(f"return document.querySelector('#pairs [aria-pressed=true]')?.textContent === {name!r}")
    click(session, '#refresh-project')
    session.wait(f"return document.querySelector('#pairs [aria-pressed=true]')?.textContent === {name!r}")
    capture_review(session, desktop_fixture, 'pairs', '#inventory-title')
    pair_hash = session.js('return location.hash')
    click(session, '#catalog-return')
    session.wait("return document.querySelector('#route')?.textContent === '/relay' && !document.querySelector('#inspect')?.disabled")
    assert session.js('return location.hash') == pair_hash.replace('#/pairs', '#/relay', 1)
    assert session.js("return document.querySelector('#pairs [aria-pressed=true]').textContent") == name
    session.call('POST', '/refresh', {})
    session.wait("return document.querySelectorAll('#pairs button').length === 2")
    assert session.js("return document.querySelector('#inspect').disabled && !document.querySelector('#pairs [aria-pressed=true]')")

    click(session, '#open-projects')
    for name, expected in [('Unpaired fixture' if desktop_fixture else 'Unpaired project', '0 matched Pairs'),
                           ('Offline fixture' if desktop_fixture else 'Offline project', None)]:
        search(name)
        open_result(name)
        if expected:
            session.wait(f"return document.querySelector('#pair-diagnostics [role=status]')?.textContent.includes({expected!r})")
            click(session, 'nav.catalog-nav a[href^="#/pairs"]')
            session.wait("return document.querySelector('#pairs').textContent.includes('No matched Pair.')")
        else:
            session.wait("return document.querySelector('#project-diagnostics [role=status]')?.textContent.includes('directory is unavailable')")
            assert session.js("return !document.querySelector('#pairs button')")
        click(session, 'nav.catalog-nav a[href^="#/projects"]')
        session.wait("return !!document.querySelector('#catalog-search')")
    session.js(f"location.hash = '#/project-center?{query}&projectId=deleted-project'")
    session.wait("return document.querySelector('#project-diagnostics [role=alert]')?.textContent.includes('not available in this scope')")
    click(session, '#catalog-return')
    session.wait("return document.querySelector('#route')?.textContent === '/relay'")
    assert session.js('return location.hash') == '#/relay?' + query + '&projectId=deleted-project'
    assert session.js("return document.querySelector('#inspect').disabled && !document.querySelector('#pairs [aria-pressed=true]')")


def exercise_pair_details(session, base, desktop_fixture=False):
    query = 'filter=a%20b&filter=%3F&pairId=hub-fixture-lumen'
    session.call('POST', '/url', {'url': base + '?pair-details=1#/relay?' + query})
    pick_project(session, None if desktop_fixture else 'lumen')
    desk = session.js('return location.hash')
    click(session, '#open-pairs')
    session.wait("return !!document.querySelector('#hub-preview-0') && !!document.querySelector('#pairs button')")
    assert session.js("return !document.querySelector('#pairs [aria-pressed=true], #vr-pair-detail, #hub-unlink-impact')")
    pair_hash = session.js('return location.hash')
    click(session, '#hub-preview-0')
    session.wait("return document.activeElement.id === 'hub-impact-title' && document.querySelector('#hub-manifest-impact')?.textContent.includes('2 entries')")
    assert session.js("return document.querySelector('#hub-profile-impact').textContent.includes('1 other') && !document.querySelector('#hub-confirm-unlink, #pairs [aria-pressed=true]')")
    assert session.js('return location.hash') == pair_hash
    capture_review(session, desktop_fixture, 'hub-unlink-preview', '#hub-impact-title')
    click(session, '#hub-close-impact')
    session.wait("return document.activeElement.id === 'hub-preview-0' && !document.querySelector('#hub-unlink-impact')")
    click(session, '#pairs li:nth-child(2) button')
    session.wait("return document.querySelector('#vr-pair-detail')?.textContent.includes('VR Profile ID')")
    assert session.js("return !document.querySelector('#vr-pair-detail').textContent.includes('hub-fixture-lumen') && document.querySelector('#vr-pair-detail').textContent.includes('Git root')")
    capture_review(session, desktop_fixture, 'vr-pair-detail', '#vr-pair-title')
    click(session, '#hub-preview-0')
    session.wait("return !!document.querySelector('#hub-unlink-impact') && !!document.querySelector('#pairs li:nth-child(2) [aria-pressed=true]')")
    click(session, '#catalog-return')
    session.wait(f"return location.hash === {desk!r} && !!document.querySelector('#pairs li:nth-child(2) [aria-pressed=true]')")
    click(session, '#open-pairs')
    session.wait("return !!document.querySelector('#hub-preview-0') && !document.querySelector('#hub-unlink-impact')")
    session.js(f"location.hash = '#/pairs?{query}&projectId=not-registered'")
    session.wait("return !!document.querySelector('#hub-pair-detail [role=alert]') && !document.querySelector('#hub-preview-0, #hub-unlink-impact, #vr-pair-detail')")
    session.js(f"location.hash = {pair_hash!r}")
    session.wait("return !!document.querySelector('#hub-preview-0') && !document.querySelector('#hub-unlink-impact, #pairs [aria-pressed=true]')")


def exercise_hub_unlink(session, base, desktop_fixture=False):
    query = 'filter=a%20b&filter=%3F&pairId=hub-fixture-lumen'
    session.call('POST', '/url', {'url': base + '?hub-unlink=1#/relay?' + query})
    pick_project(session, None if desktop_fixture else 'lumen')
    desk = session.js('return location.hash')
    click(session, '#open-pairs')
    session.wait("return !!document.querySelector('#hub-preview-0') && !!document.querySelector('#pairs li:nth-child(2) button')")
    pair_hash = session.js('return location.hash')
    click(session, '#pairs li:nth-child(2) button')
    session.wait("return !!document.querySelector('#vr-pair-detail')")
    vr_detail = session.js("return document.querySelector('#vr-pair-detail').textContent")

    def review():
        click(session, '#hub-preview-0')
        session.wait("return document.activeElement.id === 'hub-impact-title' && !document.querySelector('#hub-confirm-unlink')")
        click(session, '#hub-review-unlink')
        session.wait("return document.activeElement.id === 'hub-confirm-title' && !!document.querySelector('#hub-confirm-unlink')")

    review()
    capture_review(session, desktop_fixture, 'hub-unlink-review', '#hub-confirm-title')
    click(session, '#hub-cancel-unlink')
    session.wait("return document.activeElement.id === 'hub-preview-0' && !document.querySelector('#hub-confirm-unlink')")
    review()
    click(session, '#catalog-return')
    session.wait(f"return location.hash === {desk!r} && !document.querySelector('#hub-confirm-unlink')")
    click(session, '#open-pairs')
    session.wait(f"return location.hash === {pair_hash!r} && !!document.querySelector('#hub-preview-0') && !document.querySelector('#hub-unlink-impact')")
    review()
    click(session, '#hub-confirm-unlink')
    session.wait("return document.activeElement.id === 'hub-unlink-notice' && document.querySelector('#hub-unlink-notice').textContent.includes('unlink verified') && document.querySelector('#hub-pair-detail').textContent.includes('No Hub Pair records')")
    assert session.js('return location.hash') == pair_hash
    assert session.js("return document.querySelector('#vr-pair-detail').textContent") == vr_detail
    capture_review(session, desktop_fixture, 'hub-unlink-verified', '#hub-unlink-notice')
    if not desktop_fixture:
        # A different Pair simulates a lost readback. The block also follows the
        # Hub record when reached through its other project, not just this URL.
        session.js("location.hash = '#/pairs?projectId=quartz'")
        session.wait("return !!document.querySelector('#hub-preview-0')")
        review()
        click(session, '#hub-confirm-unlink')
        session.wait("return document.querySelector('#hub-unlink-notice')?.textContent.includes('could not be verified')")
        capture_review(session, False, 'hub-unlink-unknown', '#hub-unlink-notice')
        session.js("location.hash = '#/pairs?projectId=ember'")
        session.wait("return document.querySelector('#hub-pair-detail').textContent.includes('Hub Quartz link') && !document.querySelector('#hub-unlink-notice')")
        click(session, '#hub-preview-0')
        session.wait("return document.querySelector('#hub-unlink-impact [role=alert]')?.textContent.includes('Do not retry') && !document.querySelector('#hub-review-unlink')")
        session.js("location.hash = '#/pairs?projectId=orbit'")
        session.wait("return document.querySelector('#hub-pair-detail').textContent.includes('No Hub Pair records')")


def exercise_hub_create(session, base, desktop_fixture=False):
    query = 'filter=a%20b&filter=%3F&pairId=vr-not-a-hub-id'
    session.call('POST', '/url', {'url': base + '?hub-create=1#/relay?' + query})
    pick_project(session, None if desktop_fixture else 'lumen')
    desk = session.js('return location.hash')
    click(session, '#open-pairs')
    click(session, '#pairs li:nth-child(2) button')
    session.wait("return !!document.querySelector('#vr-pair-detail')")
    pair_hash = session.js('return location.hash')
    vr_detail = session.js("return document.querySelector('#vr-pair-detail').textContent")
    new_peer = 'New Hub target fixture' if desktop_fixture else 'Ember'
    existing_peer = 'Z Hub Git fixture' if desktop_fixture else 'Orbit'
    name = 'Atlas fixture Hub creation'

    def enter(field, value):
        session.js(f"const el = document.querySelector('#hub-create-{field}'); el.value = {value!r}; el.dispatchEvent(new Event('input', {{bubbles:true}}));")

    def select(field, label):
        option = f"Array.from(document.querySelector('#hub-create-{field}').options).find(opt => opt.textContent.startsWith({label!r}))"
        session.wait(f"return !!({option})")
        session.js(f"const el = document.querySelector('#hub-create-{field}'); el.value = ({option}).value; el.dispatchEvent(new Event('change', {{bubbles:true}}));")

    def fill(peer, name, source='docs/examples'):
        session.wait("return !!document.querySelector('#hub-create-name')")
        enter('name', name)
        select('peer', peer)
        select('profile', 'Hub shared fixture Profile')
        select('identity', 'Fixture Git identity')
        enter('source', source)
        session.js("const el = document.querySelector('#hub-create-snapshot'); el.checked = false; el.dispatchEvent(new Event('change', {bubbles:true}));")

    def review():
        click(session, '#hub-create-prepare')
        session.wait("return document.activeElement.id === 'hub-create-review' && !!document.querySelector('#hub-create-confirm')")

    click(session, '#hub-create-open')
    fill(existing_peer, name)
    click(session, '#hub-create-prepare')
    session.wait("return document.querySelector('#hub-create-notice')?.textContent.includes('already uses') && !document.querySelector('#hub-create-confirm')")
    fill(new_peer, name, '../outside')
    click(session, '#hub-create-prepare')
    session.wait("return document.querySelector('#hub-create-notice')?.textContent.includes('literal relative') && !document.querySelector('#hub-create-confirm')")
    enter('search', new_peer)
    click(session, '#hub-create-find')
    session.wait("return document.querySelector('#hub-create-peer')?.options.length === 2")
    enter('source', 'docs/examples')
    review()
    capture_review(session, desktop_fixture, 'hub-create-review', '#hub-create-review')
    click(session, '#hub-create-edit')
    session.wait("return document.querySelector('#hub-create-source')?.value === 'docs/examples' && !document.querySelector('#hub-create-confirm')")
    review()
    click(session, '#hub-create-cancel')
    session.wait("return document.activeElement.id === 'hub-create-open' && !document.querySelector('#hub-create-confirm')")
    click(session, '#hub-create-open')
    fill(new_peer, name)
    review()
    click(session, '#catalog-return')
    session.wait(f"return location.hash === {desk!r} && !document.querySelector('#hub-create-confirm')")
    click(session, '#open-pairs')
    session.wait(f"return location.hash === {pair_hash!r} && !document.querySelector('.hub-pair-list')?.textContent.includes({name!r})")
    click(session, '#hub-create-open')
    fill(new_peer, name)
    peer_id = session.js("return document.querySelector('#hub-create-peer').value")
    review()
    click(session, '#hub-create-confirm')
    session.wait(f"return document.activeElement.id === 'hub-create-notice' && document.querySelector('#hub-create-notice').textContent.includes('created and verified') && document.querySelector('.hub-pair-list')?.textContent.includes({name!r})")
    assert session.js('return location.hash') == pair_hash
    assert session.js("return document.querySelector('#vr-pair-detail').textContent") == vr_detail
    capture_review(session, desktop_fixture, 'hub-create-verified', '#hub-create-notice')
    session.js(f"location.hash = '#/pairs?projectId=' + encodeURIComponent({peer_id!r})")
    session.wait(f"return document.querySelector('.hub-pair-list')?.textContent.includes({name!r}) && !document.querySelector('#hub-create-notice')")
    click(session, '#hub-preview-0')
    session.wait("return document.querySelector('#hub-manifest-impact')?.textContent.includes('No local sync manifest')")
    if not desktop_fixture:
        session.js("location.hash = '#/pairs?projectId=nova'")
        session.wait("return document.querySelector('#hub-pair-detail').textContent.includes('No Hub Pair records')")
        click(session, '#hub-create-open')
        fill('Ember', 'Unverified Hub creation')
        review()
        click(session, '#hub-create-confirm')
        session.wait("return document.querySelector('#hub-create-notice')?.textContent.includes('could not be verified') && !document.querySelector('#hub-create-open')")
        capture_review(session, False, 'hub-create-unknown', '#hub-create-notice')
        session.js("location.hash = '#/pairs?projectId=ember'")
        session.wait("return document.querySelector('.hub-pair-list')?.textContent.includes('Unverified Hub creation') && !document.querySelector('#hub-create-open')")


def exercise_hub_edit(session, base, desktop_fixture=False):
    query = 'filter=a%20b&filter=%3F&pairId=vr-not-a-hub-id'
    session.call('POST', '/url', {'url': base + '?hub-edit=1#/relay?' + query})
    pick_project(session, None if desktop_fixture else 'lumen')
    desk = session.js('return location.hash')
    click(session, '#open-pairs')
    click(session, '#pairs li:nth-child(2) button')
    session.wait("return !!document.querySelector('#vr-pair-detail')")
    pair_hash = session.js('return location.hash')
    vr_detail = session.js("return document.querySelector('#vr-pair-detail').textContent")
    old_name = 'lumen' if desktop_fixture else 'Hub Lumen link'
    name = 'Atlas fixture Hub rename'

    def edit_button(label):
        expression = f"Array.from(document.querySelectorAll('.hub-pair-list li')).find(row => row.querySelector('h3').textContent === {label!r})?.querySelector('[id^=hub-edit-]')"
        session.wait(f"return !!({expression})")
        return '#' + session.js(f"return ({expression}).id")

    def open_edit(label):
        selector = edit_button(label)
        click(session, selector)
        session.wait(f"return document.activeElement.id === 'hub-create-title' && document.querySelector('#hub-create-name')?.value === {label!r}")
        return selector

    def enter(field, value):
        session.js(f"const el = document.querySelector('#hub-create-{field}'); el.value = {value!r}; el.dispatchEvent(new Event('input', {{bubbles:true}}));")

    def select(field, label):
        option = f"Array.from(document.querySelector('#hub-create-{field}').options).find(opt => opt.textContent.startsWith({label!r}))"
        session.wait(f"return !!({option})")
        return session.js(f"const el = document.querySelector('#hub-create-{field}'); el.value = ({option}).value; el.dispatchEvent(new Event('change', {{bubbles:true}})); return el.value;")

    def rename():
        enter('name', name)
        session.js("const el = document.querySelector('#hub-create-snapshot'); el.checked = false; el.dispatchEvent(new Event('change', {bubbles:true}));")

    def review():
        click(session, '#hub-create-prepare')
        session.wait("return document.activeElement.id === 'hub-create-review' && !!document.querySelector('#hub-create-confirm')")

    opener = open_edit(old_name)
    assert session.js("return !!document.querySelector('#hub-edit-manifest-lock') && ['peer','source','profile','identity'].every(key => document.querySelector('#hub-create-' + key).disabled)")
    click(session, '#hub-create-prepare')
    session.wait("return document.querySelector('#hub-create-notice')?.textContent.includes('Nothing changed') && !document.querySelector('#hub-create-confirm')")
    rename()
    review()
    assert session.js("return document.querySelector('.metadata-comparison').textContent.includes('Current') && document.querySelector('.metadata-comparison').textContent.includes('Proposed')")
    capture_review(session, desktop_fixture, 'hub-edit-review', '#hub-create-review')
    click(session, '#hub-create-edit')
    session.wait(f"return document.querySelector('#hub-create-name')?.value === {name!r} && !document.querySelector('#hub-create-confirm')")
    review()
    click(session, '#hub-create-cancel')
    session.wait(f"return document.activeElement.id === {opener[1:]!r} && !document.querySelector('#hub-create-confirm')")
    open_edit(old_name)
    rename()
    review()
    click(session, '#catalog-return')
    session.wait(f"return location.hash === {desk!r} && !document.querySelector('#hub-create-confirm')")
    click(session, '#open-pairs')
    open_edit(old_name)
    rename()
    review()
    click(session, '#hub-create-confirm')
    session.wait(f"return document.activeElement.id === 'hub-create-notice' && document.querySelector('#hub-create-notice').textContent.includes('updated and verified') && document.querySelector('.hub-pair-list')?.textContent.includes({name!r})")
    assert session.js('return location.hash') == pair_hash
    assert session.js("return document.querySelector('#vr-pair-detail').textContent") == vr_detail
    capture_review(session, desktop_fixture, 'hub-edit-verified', '#hub-create-notice')
    if desktop_fixture:
        open_edit('Hub editable fixture')
        assert session.js("return !document.querySelector('#hub-edit-manifest-lock') && !document.querySelector('#hub-create-peer').disabled")
        enter('name', 'Atlas fixture Hub binding edited')
        new_peer = select('peer', 'Alternate Hub target fixture')
        select('profile', 'Alternate Hub Profile')
        select('identity', 'Fixture Git identity')
        enter('source', 'docs/examples')
        review()
        capture_review(session, True, 'hub-edit-binding-review', '#hub-create-review')
        click(session, '#hub-create-confirm')
        session.wait("return document.querySelector('#hub-create-notice')?.textContent.includes('updated and verified') && document.querySelector('.hub-pair-list')?.textContent.includes('Atlas fixture Hub binding edited')")
        session.js(f"location.hash = '#/pairs?projectId=' + encodeURIComponent({new_peer!r})")
        session.wait("return document.querySelector('.hub-pair-list')?.textContent.includes('Atlas fixture Hub binding edited') && !document.querySelector('#hub-create-notice')")
        click(session, '#hub-preview-0')
        session.wait("return document.querySelector('#hub-manifest-impact')?.textContent.includes('No local sync manifest')")
    else:
        session.js("location.hash = '#/pairs?projectId=quartz'")
        open_edit('Hub Quartz link')
        enter('name', 'Unverified Hub edit')
        review()
        click(session, '#hub-create-confirm')
        session.wait("return document.querySelector('#hub-create-notice')?.textContent.includes('edit could not be verified') && document.querySelector('.hub-pair-list')?.textContent.includes('Unverified Hub edit')")
        capture_review(session, False, 'hub-edit-unknown', '#hub-create-notice')
        session.js("location.hash = '#/pairs?projectId=ember'")
        session.wait("return !document.querySelector('#hub-create-notice') && document.querySelector('.hub-pair-list')?.textContent.includes('Unverified Hub edit')")
        selector = edit_button('Unverified Hub edit')
        assert session.js(f"return document.querySelector({selector!r}).disabled")
        click(session, '#hub-preview-0')
        session.wait("return document.querySelector('#hub-unlink-impact [role=alert]')?.textContent.includes('earlier edit') && !document.querySelector('#hub-review-unlink')")


def exercise_hub_profiles(session, base, desktop_fixture=False):
    query = 'filter=a%20b&filter=%3F&pairId=fixture-vr-profile'
    session.call('POST', '/url', {'url': base + '?hub-profiles=1#/pairs?' + query})
    session.wait("return document.querySelector('#route')?.textContent === '/pairs' && document.querySelector('#project')?.textContent === 'Not supplied'")
    initial = session.js('return location.hash')

    def open_profiles():
        click(session, '#hub-profiles-toggle')
        session.wait("return document.activeElement.id === 'hub-profile-search' && !!document.querySelector('#hub-profile-list')")

    def search(value):
        session.js(f"const field = document.querySelector('#hub-profile-search'); field.value = {value!r}; field.dispatchEvent(new Event('input', {{bubbles:true}}));")
        click(session, '#hub-profile-find')

    def preview(name):
        expression = f"Array.from(document.querySelectorAll('#hub-profile-list li')).find(row => row.querySelector('strong').textContent === {name!r})?.querySelector('button')"
        session.wait(f"return !!({expression})")
        opener = session.js(f"return ({expression}).id")
        click(session, '#' + opener)
        session.wait(f"return document.activeElement.id === 'hub-profile-impact-title' && document.querySelector('#{opener}').getAttribute('aria-pressed') === 'true' && !!document.querySelector('#hub-profile-ref-total')")
        return opener

    open_profiles()
    opener = preview('Hub shared fixture Profile')
    counts = session.js("return ['total', 'with', 'without'].map(name => Number(document.querySelector('#hub-profile-ref-' + name).textContent))")
    assert counts == ([24, 3, 21] if desktop_fixture else [2, 1, 1]), counts
    assert session.js("return !document.querySelector('#hub-profile-impact button[id*=confirm]') && document.querySelector('#hub-profile-impact').textContent.includes('present · 2 entries') && document.querySelector('#hub-profile-impact').textContent.includes('No local sync manifest.')")
    if desktop_fixture:
        assert session.js("return document.querySelector('#hub-profile-ref-restricted').textContent.includes('1 with a manifest, 0 without') && !document.querySelector('#hub-profile-impact').textContent.includes('Hidden-side link') && !document.querySelector('#hub-profile-impact').textContent.includes('hub-fixture-hidden') && !document.querySelector('#hub-profile-impact').textContent.includes('Hidden fixture')")
        assert session.js("return document.querySelector('#hub-profile-reference-list').textContent.includes('present, empty') && document.querySelector('#hub-profile-reference-list').textContent.includes('Bidirectional (advanced)')")
        click(session, '#hub-profile-references-next')
        session.wait("return document.querySelector('#hub-profile-reference-list')?.children.length === 3 && !!document.querySelector('#hub-profile-reference-list')?.textContent.includes('Z Profile reference 21')")
        assert session.js("return document.querySelector('#hub-profile-ref-total').textContent === '24'")
        click(session, '#hub-profile-references-previous')
        session.wait("return document.querySelector('#hub-profile-reference-list')?.children.length === 20")
    click(session, '#hub-profile-impact-refresh')
    session.wait("return document.activeElement.id === 'hub-profile-impact-title' && !!document.querySelector('#hub-profile-ref-total')")
    capture_review(session, desktop_fixture, 'hub-profile-impact', '#hub-profile-impact-title')
    click(session, '#hub-profile-impact-close')
    session.wait(f"return document.activeElement.id === {opener!r} && !document.querySelector('#hub-profile-impact')")

    if desktop_fixture:
        search('ZZ Directory fixture')
        session.wait("return document.querySelector('#hub-profile-total')?.textContent.includes('23 matching')")
        preview('ZZ Directory fixture 01')
        click(session, '#hub-profile-directory-next')
        session.wait("return document.querySelector('#hub-profile-list')?.children.length === 3 && !document.querySelector('#hub-profile-impact')")
        preview('ZZ Directory fixture 23')
        click(session, '#hub-profile-directory-previous')
        session.wait("return document.querySelector('#hub-profile-list')?.children.length === 20 && document.querySelector('#hub-profile-search').value === 'ZZ Directory fixture'")
    search('hub-unused-fixture')
    preview('Unused Hub fixture Profile')
    assert session.js("return document.querySelector('#hub-profile-ref-total').textContent === '0' && !document.querySelector('#hub-profile-reference-list')")
    capture_review(session, desktop_fixture, 'hub-profile-unused', '#hub-profile-impact-title')
    search('fixture-vr-profile')
    session.wait("return document.querySelector('#hub-profile-total')?.textContent === 'No matching Hub Profiles.' && !document.querySelector('#hub-profile-impact')")
    assert session.js('return location.hash') == initial

    if not desktop_fixture:
        selected = initial + '&projectId=lumen'
        session.js(f"location.hash = {selected!r}")
        session.wait("return document.querySelector('#hub-profiles-toggle')?.getAttribute('aria-expanded') === 'false'")
        click(session, '#pairs li:nth-child(2) button')
        session.wait("return !!document.querySelector('#vr-pair-detail')")
        vr_detail = session.js("return document.querySelector('#vr-pair-detail').textContent")
        open_profiles()
        preview('Hub shared fixture Profile')
        assert session.js('return location.hash') == selected
        assert session.js("return document.querySelector('#vr-pair-detail').textContent") == vr_detail
        click(session, '#refresh-project')
        session.wait("return document.querySelector('#hub-profiles-toggle')?.getAttribute('aria-expanded') === 'false' && !document.querySelector('#hub-profile-impact')")
        open_profiles()
        preview('Hub shared fixture Profile')
    session.js(f"location.hash = {initial + '&scope=changed'!r}")
    session.wait("return document.querySelector('#hub-profiles-toggle')?.getAttribute('aria-expanded') === 'false' && !document.querySelector('#hub-profile-impact')")


def exercise_profile_create(session, base, desktop_fixture=False):
    query = 'filter=a%20b&filter=%3F&pairId=vr-not-a-profile'
    path = '#/pairs?' + query
    session.call('POST', '/url', {'url': base + '?profile-create=1' + path})
    name = 'Atlas fixture reviewed Profile'

    def open_form():
        click(session, '#hub-profiles-toggle')
        click(session, '#profile-new-open')
        session.wait("return document.activeElement.id === 'profile-new-title'")

    def input_value(field, value):
        session.js(f"const el = document.querySelector('#profile-new-{field}'); el.value = {value!r}; el.dispatchEvent(new Event('input', {{bubbles:true}}));")

    def fill(title):
        input_value('name', title)
        input_value('include', 'docs/**\nsrc/**')
        input_value('exclude', 'scratch/**')
        input_value('required', 'README.md')
        input_value('preserved', 'generated/**')
        input_value('forbidden', 'private/**')
        for field, value in [('symlinks', 'preserve'), ('endings', 'lf')]:
            session.js(f"const el = document.querySelector('#profile-new-{field}'); el.value = {value!r}; el.dispatchEvent(new Event('change', {{bubbles:true}}));")
        click(session, '#profile-new-pre-0')
        click(session, '#profile-new-post-2')

    def review():
        click(session, '#profile-new-prepare')
        session.wait("return document.activeElement.id === 'profile-new-review' && !!document.querySelector('#profile-new-confirm')")

    open_form()
    assert session.js("return document.querySelector('#profile-new-sensitive').value.includes('.env')")
    input_value('name', 'Hub shared fixture Profile')
    click(session, '#profile-new-prepare')
    session.wait("return document.querySelector('#profile-new-notice')?.textContent.includes('already exists') && !document.querySelector('#profile-new-confirm')")
    fill(name)
    input_value('include', '../outside')
    click(session, '#profile-new-prepare')
    session.wait("return document.querySelector('#profile-new-notice')?.textContent.includes('portable relative globs') && !document.querySelector('#profile-new-confirm')")
    input_value('include', 'docs/**\nsrc/**')
    review()
    capture_review(session, desktop_fixture, 'profile-create-review', '#profile-new-review')
    click(session, '#profile-new-back')
    session.wait("return document.querySelector('#profile-new-include')?.value.includes('src/**') && document.querySelector('#profile-new-post-2')?.checked && !document.querySelector('#profile-new-confirm')")
    review()
    click(session, '#profile-new-cancel')
    session.wait("return document.activeElement.id === 'profile-new-open' && !document.querySelector('#profile-new-confirm')")
    click(session, '#profile-new-open')
    session.wait("return !!document.querySelector('#profile-new-name')")
    fill(name)
    review()
    session.js("location.hash = '#/projects'")
    session.wait("return document.querySelector('#route').textContent === '/projects' && !document.querySelector('#profile-new-confirm')")
    session.js(f"location.hash = {path!r}")
    open_form()
    fill(name)
    review()
    click(session, '#profile-new-confirm')
    session.wait(f"return document.activeElement.id === 'profile-new-notice' && document.querySelector('#profile-new-notice').textContent.includes('created and verified') && document.querySelector('#hub-profile-list')?.textContent.includes({name!r})")
    assert session.js('return location.hash') == path
    capture_review(session, desktop_fixture, 'profile-create-verified', '#profile-new-notice')
    click(session, '#hub-profile-preview-0')
    session.wait("return document.querySelector('#hub-profile-ref-total')?.textContent === '0'")
    if not desktop_fixture:
        click(session, '#profile-new-open')
        session.wait("return !!document.querySelector('#profile-new-name')")
        fill('Unverified Profile fixture')
        review()
        click(session, '#profile-new-confirm')
        session.wait("return document.querySelector('#profile-new-notice')?.textContent.includes('could not be verified') && document.querySelector('#profile-new-open')?.disabled")
        session.js("location.hash += '&scope=changed'")
        session.wait("return document.querySelector('#hub-profiles-toggle')?.getAttribute('aria-expanded') === 'false'")
        click(session, '#hub-profiles-toggle')
        session.wait("return document.querySelector('#profile-new-open')?.disabled && document.querySelector('#hub-profile-list')?.textContent.includes('Unverified Profile fixture')")


def exercise_pair_directory_rule(session, base, fixture=None):
    session.call('POST', '/url', {'url': base + '?pair-directory=1#/relay?filter=a%20b&filter=%3F'})
    pick_project(session, None if fixture else 'lumen')
    desk = session.js('return location.hash')
    click(session, '#open-pairs')
    session.wait("return document.querySelector('#route').textContent === '/pairs' && !!document.querySelector('#pairs button')")
    assert session.js("return !document.querySelector('#exclude-directory') && !document.querySelector('#pairs [aria-pressed=true]')")
    click(session, '#pairs button')

    def directory(value):
        session.wait("return !!document.querySelector('#exclude-directory')")
        session.js(f"const field = document.querySelector('#exclude-directory'); field.value = {value!r}; field.dispatchEvent(new Event('input', {{bubbles:true}}));")

    directory('../docs')
    assert session.js("return document.querySelector('#prepare-exclude').disabled")
    directory('docs')
    click(session, '#prepare-exclude')
    session.wait("return document.querySelector('#exclude-review dl')?.textContent.includes('docs/**') && !!document.querySelector('#confirm-exclude')")
    capture_review(session, fixture, 'pair-directory-review', '#exclude-title')
    click(session, '#cancel-pair-exclude')
    session.wait("return document.activeElement.id === 'exclude-directory' && !document.querySelector('#confirm-exclude')")
    directory('docs')
    click(session, '#prepare-exclude')
    session.wait("return !!document.querySelector('#confirm-exclude')")
    click(session, '#catalog-return')
    session.wait(f"return location.hash === {desk!r}")
    click(session, '#open-pairs')
    session.wait("return !!document.querySelector('#exclude-directory') && !document.querySelector('#confirm-exclude')")
    directory('docs')
    click(session, '#prepare-exclude')
    click(session, '#confirm-exclude')
    session.wait("return !!document.querySelector('#exclude-applied') && !document.querySelector('#confirm-exclude')")
    capture_review(session, fixture, 'pair-directory-readback', '#exclude-title')
    directory('docs')
    click(session, '#prepare-exclude')
    session.wait("return document.querySelector('#exclude-review [role=status]')?.textContent.includes('Already excluded')")
    assert session.js("return !document.querySelector('#confirm-exclude')")
    if not fixture:
        click(session, '#pairs li:nth-child(2) button')
        directory('docs')
        click(session, '#prepare-exclude')
        assert session.js("return !!document.querySelector('#confirm-exclude')")
        click(session, '#pairs li:first-child button')
        session.wait("return !!document.querySelector('#exclude-directory') && !document.querySelector('#confirm-exclude')")
    click(session, '#catalog-return')
    session.wait(f"return location.hash === {desk!r}")
    click(session, '#inspect')
    if fixture:
        session.wait("return document.querySelector('#preview')?.textContent.toLowerCase().includes('baseline')")
    else:
        session.wait("return [...document.querySelectorAll('#preview .planned-path')].some(e => e.textContent === 'src/theme.css')")
        assert session.js("return ![...document.querySelectorAll('#preview .planned-path')].some(e => e.textContent === 'docs/usage.md')")
        pick_project(session, 'nova')
        click(session, '#open-pairs')
        click(session, '#pairs button')
        directory('docs')
        click(session, '#prepare-exclude')
        click(session, '#confirm-exclude')
        session.wait("return document.querySelector('#exclude-review [role=alert]')?.textContent.includes('not verified') && document.querySelector('#prepare-exclude').hidden")
        click(session, '#catalog-return')
        session.wait("return [...document.querySelectorAll('main [role=status]')].some(e => e.textContent.includes('Copy review is unavailable')) && !document.querySelector('#prepare-copy, #confirm-copy')")
        click(session, '#open-pairs')
        session.wait("return document.querySelector('#exclude-review [role=alert]')?.textContent.includes('not verified')")


def exercise_exclude(session, base, fixture=None):
    session.call('POST', '/url', {'url': base + '?exclude=1#/relay?filter=a+b&filter=%3F'})
    select_fixture(session, None if fixture else 'lumen-exclude')
    origin = session.js('return location.hash')

    registry = fixture / 'data/com.v-cli.vibehub.atlas/vr/state.json' if fixture else None
    before = registry.read_bytes() if registry else None

    def unchanged():
        if registry:
            assert registry.read_bytes() == before

    def draft():
        session.js("const input = document.querySelector('#scope-note'); input.value = 'Exclude scratch/'; input.dispatchEvent(new Event('input', {bubbles:true}));")
        click(session, '#assistant-input button')
        session.wait("return document.querySelector('#handoff-suggestion')?.textContent.includes('Keep scratch/ private')")
        click(session, '#adopt-handoff')
        session.wait("return document.querySelector('#handoff-draft')?.textContent.includes('did not change sync rules')")
        assert session.js("return !document.querySelector('#confirm-exclude')")
        unchanged()

    def review():
        click(session, '#open-handoff-draft')
        session.wait("return document.activeElement.id === 'exclude-title'")
        assert session.js("return !document.querySelector('#confirm-exclude, #prepare-copy')")
        click(session, '#prepare-exclude')
        session.wait("return !!document.querySelector('#confirm-exclude')")
        unchanged()

    def preview(expected, scratch):
        click(session, '#inspect')
        session.wait("return !document.querySelector('#preview')?.hidden && !document.querySelector('#inspect')?.disabled")
        evidence = session.js("return document.querySelector('#preview').innerText")
        assert f'{expected} planned' in evidence, evidence
        assert session.js("return [...document.querySelectorAll('#preview .planned-path')].some(e => e.textContent === 'scratch/notes.txt')") == scratch
        click(session, '#preview button')

    preview(3, True)
    draft()
    review()
    capture_review(session, fixture, 'exclude-review', '#exclude-title')
    click(session, '#close-exclude')
    preview(3, True)
    unchanged()
    review()
    settings_roundtrip(session)
    assert session.js("return !document.querySelector('#handoff-draft, #exclude-review')")
    unchanged()
    draft()
    review()
    click(session, '#confirm-exclude')
    session.wait("return !!document.querySelector('#exclude-applied')")
    assert session.js("return !document.querySelector('#confirm-copy, #confirm-exclude') && document.querySelector('#preview').hidden")
    capture_review(session, fixture, 'exclude-readback', '#exclude-title')
    click(session, '#close-exclude')
    session.wait("return document.activeElement.id === 'inspect'")
    assert session.js('return location.hash') == origin
    assert session.js("return !!document.querySelector('#pairs [aria-pressed=true]')")
    if fixture:
        # This disposable Pair has an existing baseline. VR must not repurpose it
        # under a different profile, and Atlas must not attempt a reset.
        click(session, '#inspect')
        session.wait("return document.querySelector('#preview [role=status]')?.textContent.includes('baseline needs review')")
        assert session.js("return !document.querySelector('#preview .planned-path, #confirm-copy')")
        capture_review(session, fixture, 'exclude-baseline-blocked', '#review-title')
        click(session, '#preview button')
        click(session, '#prepare-copy')
        session.wait("return document.querySelector('#handoff [role=alert]')?.textContent.includes('baseline needs review')")
        assert session.js("return !document.querySelector('#confirm-copy')")
    else:
        preview(2, False)
    click(session, '#open-handoff-draft')
    click(session, '#prepare-exclude')
    session.wait("return document.querySelector('#exclude-review [role=status]')?.textContent.includes('Already excluded')")
    assert session.js("return !document.querySelector('#confirm-exclude')")
    if fixture:
        assert (fixture / 'workspace/private/scratch/notes.txt').is_file()
        return

    select_fixture(session, 'nova')
    draft()
    review()
    click(session, '#confirm-exclude')
    session.wait("return document.querySelector('#exclude-review [role=alert]')?.textContent.includes('not verified')")
    assert session.js("return document.querySelector('#prepare-exclude').hidden && !document.querySelector('#confirm-exclude, #prepare-copy')")
    settings_roundtrip(session)
    draft()
    click(session, '#open-handoff-draft')
    session.wait("return document.querySelector('#exclude-review [role=alert]')?.textContent.includes('not verified')")
    assert session.js("return document.querySelector('#prepare-exclude').hidden && !document.querySelector('#confirm-exclude, #prepare-copy')")


def exercise_foundation(session, fixture):
    origin = session.js('return location.hash')
    selected_pair = session.js("return document.querySelector('#pairs [aria-pressed=true]').textContent")

    def search(selector, value):
        session.js(f"const el = document.querySelector({selector!r}); el.focus(); el.value = {value!r}; el.dispatchEvent(new Event('input', {{bubbles:true}}));")

    def check_fit():
        assert session.js("const main = document.querySelector('main'); return main.scrollWidth <= main.clientWidth + 1")

    for path, query, label in [('/accounts', 'author', 'Atlas fixture author' if fixture else 'Lumen author'),
                               ('/tools', 'viberemote', 'VibeRemote')]:
        if path == '/accounts':
            session.js("window.dispatchEvent(new KeyboardEvent('keydown', {key:'k', ctrlKey:true}));")
            session.wait("return document.activeElement.id === 'finder-query'")
            search('#finder-query', 'accounts')
            click(session, 'dialog li:not([hidden]) a[href^="#/accounts"]')
        else:
            click(session, f'.top nav a[href^="#{path}"]')
        session.wait(f"return [...document.querySelectorAll('.directory-row strong')].some(row => row.textContent === {label!r})")
        if path == '/accounts':
            account = 'atlas-reviewer' if fixture else 'Work'
            assert session.js(f"return [...document.querySelectorAll('.directory-row strong')].some(row => row.textContent === {account!r})")
            assert session.js("return !document.querySelector('main').innerText.includes('/not-installed/fixture-gh')")
        # Hash navigation focuses the new heading on the next animation frame.
        session.wait("return document.activeElement === document.querySelector('main h1')")
        check_fit()
        search('#directory-search', 'missing-atlas-record')
        session.wait("return document.querySelector('.directory-list')?.textContent.includes('No matching records.')")
        assert session.js("return document.activeElement.id === 'directory-search'")
        search('#directory-search', query)
        click(session, '.directory-row')
        session.wait(f"return document.activeElement.id === 'directory-detail-title' && document.activeElement.textContent === {label!r}")
        check_fit()
        capture_review(session, fixture, path[1:], '#directory-detail-title')
        click(session, '.top a[aria-label="Environment"]')
        click(session, '#settings-return')
        session.wait(f"return document.querySelector('#directory-search')?.value === {query!r} && document.querySelector('#directory-detail-title')?.textContent === {label!r}")
        if session.js('return innerWidth <= 760'):
            click(session, '.directory-back')
            session.wait("return document.activeElement.matches('.directory-row')")
        session.js(f'location.hash = {origin!r}')
        session.wait(f"return document.querySelector('#pairs [aria-pressed=true]')?.textContent === {selected_pair!r}")
        assert session.js("return !document.querySelector('#confirm-copy')")

    click(session, '.zone:nth-child(3)')
    click(session, 'dialog a[href^="#/snapshots"]')
    click(session, '#snapshot-check')
    expected = 'No VibeVersion project identity' if fixture else '2 present (not verified) · 1 missing'
    session.wait(f"return document.querySelector('#snapshot-status')?.textContent.includes({expected!r})")
    session.js('history.back()')
    session.wait(f"return location.hash === {origin!r} && document.querySelector('#pairs [aria-pressed=true]')?.textContent === {selected_pair!r}")
    check_fit()
    capture_review(session, fixture, 'foundation-desk', '.desk-title')


def exercise_handoff(session, base, fixture=None):
    audit = runpy.run_path(str(Path(__file__).with_name('atlas-a0.py')))
    routes = audit['route_walk'](session, base, 'desktop' if fixture else 'browser')
    print(f'Atlas deep links, reload and back: {len(routes)} routes')
    session.call("POST", "/url", {"url": base + "#/relay?filter=a+b&filter=%3F"})
    select_fixture(session, None if fixture else "lumen")
    exercise_foundation(session, fixture)
    adopt_brief(session, fixture, typed=True)

    def untouched():
        if fixture:
            tree = fixture / "worktree"
            assert (tree / "theme.txt").read_bytes() == b"slate\n"
            assert not (tree / "usage.md").exists()

    click(session, "#prepare-copy")
    session.wait("return !!document.querySelector('#confirm-copy')")
    untouched()
    capture_review(session, fixture, "copy-review")
    click(session, "#cancel-plan")
    session.wait("return !document.querySelector('#confirm-copy')")
    untouched()

    if fixture:
        click(session, "#prepare-copy")
        session.wait("return !!document.querySelector('#confirm-copy')")
        source = fixture / "workspace/private/usage.md"
        original = source.read_bytes()
        try:
            source.write_bytes(b"Stale fixture content\n")
            click(session, "#confirm-copy")
            session.wait("return document.querySelector('#handoff [role=alert]')?.textContent.includes('rejected')")
            untouched()
        finally:
            source.write_bytes(original)

    click(session, "#prepare-copy")
    session.wait("return !!document.querySelector('#confirm-copy')")
    # Settings and project inventory preserve the selected Pair, never its approval.
    settings_roundtrip(session)
    session.wait("return !!document.querySelector('#prepare-copy') && !document.querySelector('#confirm-copy')")
    click(session, '#prepare-copy')
    session.wait("return !!document.querySelector('#confirm-copy')")
    dest = session.js('return location.hash')
    click(session, '#open-project-center')
    click(session, 'nav.catalog-nav a[href^="#/pairs"]')
    session.wait("return !!document.querySelector('#pairs [aria-pressed=true]')")
    click(session, '#catalog-return')
    session.wait("return !!document.querySelector('#prepare-copy') && !document.querySelector('#confirm-copy')")
    assert session.js('return location.hash') == dest
    untouched()
    click(session, "#prepare-copy")
    click(session, "#confirm-copy")
    session.wait("return document.querySelector('#handoff [role=status]')?.textContent.includes('copy read back')")
    assert session.js("return !document.querySelector('#record-final') && !document.querySelector('#handoff-receipt')")
    if fixture:
        assert (fixture / "worktree/theme.txt").read_bytes() == b"iris\n"
        assert (fixture / "worktree/usage.md").read_bytes() == b"usage\n"
    if fixture:
        protected = fixture / "worktree/.env"
        try:
            protected.write_bytes(b"SYNTHETIC_MARKER=outside_managed_scope\n")
            click(session, "#read-final")
            session.wait("return document.querySelector('#handoff [role=alert]')?.textContent.includes('Recording is unavailable')")
            assert session.js("return !document.querySelector('#record-final') && !document.querySelector('#handoff').textContent.includes('SYNTHETIC_MARKER')")
            capture_review(session, fixture, "protected-final")
            click(session, "#close-final")
        finally:
            protected.unlink(missing_ok=True)
    click(session, "#read-final")
    session.wait("return document.querySelector('#record-final')?.disabled")
    assert session.js("return document.querySelector('[aria-label=\"Untracked paths\"]').textContent.includes('usage.md')")
    assert session.js("return !document.querySelector('[aria-label=\"Unstaged patch\"]').textContent.includes('usage.md')")
    capture_review(session, fixture, "final-diff")
    if fixture:
        untracked = fixture / "worktree/usage.md"
        try:
            untracked.write_bytes(b"Drift after Final diff\n")
            click(session, "#ack-untracked")
            click(session, "#record-final")
            session.wait("return !!document.querySelector('#handoff [role=alert]') && !document.querySelector('#handoff-receipt')")
        finally:
            untracked.write_bytes(b"usage\n")
        click(session, "#read-final")
    click(session, "#ack-untracked")
    session.wait("return !document.querySelector('#record-final').disabled")
    settings_roundtrip(session)
    session.wait("return !document.querySelector('#record-final') && !!document.querySelector('#read-final')")
    click(session, "#read-final")
    session.wait("return document.querySelector('#record-final')?.disabled === true && document.querySelector('#ack-untracked')?.checked === false")
    click(session, "#ack-untracked")
    click(session, "#record-final")
    session.wait("return document.querySelector('#handoff-receipt')?.textContent.includes('2 copied')")
    origin = session.js('return location.hash')
    pair_name = session.js("return document.querySelector('#pairs [aria-pressed=true]').textContent")
    click(session, '#handoff-receipt a')
    session.wait("return document.querySelector('#journal-receipt-detail')?.textContent.includes('2 copied')")
    receipt = session.js('return location.hash')
    assert receipt.startswith('#/journal/receipt/') and receipt.split('?', 1)[1] == origin.split('?', 1)[1]
    assert session.js("const main = document.querySelector('main'); return main.scrollWidth <= main.clientWidth + 1")
    capture_review(session, fixture, 'journal-receipt')
    click(session, '#journal-list-return')
    session.wait("return !!document.querySelector('#journal-search')")
    session.js("const input = document.querySelector('#journal-search'); input.value = 'no-match'; input.dispatchEvent(new Event('input', {bubbles:true}));")
    session.wait("return !document.querySelector('#session-journal li') && document.querySelector('.directory-list').textContent.includes('No matching')")
    session.js("const input = document.querySelector('#journal-search'); input.value = ''; input.dispatchEvent(new Event('input', {bubbles:true}));")
    click(session, '#session-journal li a')
    session.wait(f"return location.hash === {receipt!r} && !!document.querySelector('#receipt-return')")
    click(session, '#receipt-return')
    session.wait(f"return location.hash === {origin!r} && document.activeElement.id === 'handoff-title'")
    assert session.js("return document.querySelector('#pairs [aria-pressed=true]').textContent") == pair_name
    assert session.js("return !document.querySelector('#confirm-copy, #record-final, #handoff-draft')")
    assert session.js("return !!document.querySelector('#handoff-receipt')")

    select_fixture(session, 'Orbit fixture' if fixture else 'orbit')
    adopt_brief(session, fixture)
    click(session, '#prepare-copy')
    session.wait("return document.querySelector('#handoff [role=status]')?.textContent.includes('Plan blocked')")
    assert session.js("return !document.querySelector('#confirm-copy, #handoff-receipt')")
    assert session.js("return document.querySelector('#handoff').textContent.includes('Nothing can be copied from this plan')")
    capture_review(session, fixture, 'orbit-blocked')
    if fixture:
        assert (fixture / 'orbit-tree/conflict.txt').read_text() == 'target edit\n'
        assert not (fixture / 'orbit-tree/would-copy.txt').exists()
    wrong_scope = receipt.split('?', 1)[0] + '?projectId=not-this-project'
    session.js(f'location.hash = {wrong_scope!r}')
    session.wait("return document.querySelector('main').textContent.includes('Receipt not available')")
    session.js(f'location.hash = {receipt!r}')
    session.wait("return !!document.querySelector('#journal-receipt-detail')")
    session.call('POST', '/refresh', {})
    session.wait("return document.querySelector('main')?.textContent.includes('Receipt not available')")
    if fixture:
        return
    click(session, '#home')
    select_fixture(session, "pearl")
    click(session, "#prepare-copy")
    session.wait("return document.querySelector('#handoff [role=status]')?.textContent.includes('No files to copy')")
    click(session, "#cancel-plan")
    click(session, "#read-final")
    click(session, "#record-final")
    session.wait("return document.querySelector('#handoff-receipt')?.textContent.includes('0 copied')")
    select_fixture(session, "nova")
    click(session, "#prepare-copy")
    click(session, "#confirm-copy")
    click(session, "#read-final")
    session.wait("return !!document.querySelector('#handoff [role=alert]')")
    assert session.js("return !document.querySelector('#prepare-copy') && !document.querySelector('#confirm-copy') && !document.querySelector('#handoff-receipt')")
    click(session, '.top a[href^="#/journal"]')
    session.wait("return document.querySelector('#route')?.textContent === '/journal'")
    click(session, "#home")
    click(session, "#pairs button")
    session.wait("return document.querySelector('#handoff [role=status]')?.textContent.includes('result unknown')")


def smoke(session, base, desktop, desktop_fixture=False):
    session.call("POST", "/url", {"url": base + LINK})
    session.wait("return document.querySelector('#route')?.textContent === '/relay'")
    assert session.js("return document.querySelector('#project').textContent") == "r0/fixture"
    if desktop:
        session.wait("return document.querySelector('#host-status')?.textContent.startsWith('Desktop version: ')")
        version = json.loads((ROOT / "src-tauri/tauri.conf.json").read_text())["version"]
        assert session.js("return document.querySelector('#host-status').textContent") == f"Desktop version: {version}"
        # These legacy/core commands are not part of the candidate surface.
        for cmd in ["plugin:app|name", "get_app_info", "prepare_relay_exclude", "apply_vr_exclude", "add_project", "create_workspace_root"]:
            assert session.call("POST", "/execute/async", {
                "script": "const [cmd, done] = arguments; window.__TAURI_INTERNALS__.invoke(cmd).then(() => done(false), () => done(true));",
                "args": [cmd],
            }), f"Unexpected access to {cmd}"
    else:
        assert session.js("return document.querySelector('#host-status').textContent") == "Browser mode · no desktop IPC"
        assert session.js("return !window.isTauri && !window.__TAURI_INTERNALS__")

    # Activate the anchor without relying on the native window having focus.
    session.js("document.querySelector('#home').click()")
    session.wait("return document.querySelector('#route')?.textContent === '/'")
    assert session.js("return location.hash") == "#/?projectId=r0%2Ffixture&filter=a+b"
    for direction, route in [("back", "/relay"), ("forward", "/"), ("back", "/relay")]:
        session.js(f"history.{direction}()")
        session.wait(f"return document.querySelector('#route')?.textContent === {route!r}")
    assert session.js("return location.hash") == LINK
    session.call("POST", "/refresh", {})
    session.wait("return document.querySelector('#route')?.textContent === '/relay'")
    assert session.js("return document.querySelector('#project').textContent") == "r0/fixture"
    session.wait("return document.querySelector('#projects').textContent.includes('projects · page 1')")
    session.wait("return document.querySelector('#pairs').textContent.includes('not available in this scope')")
    if not desktop or desktop_fixture:
        exercise_desk(session, desktop_fixture)
    if not desktop:
        for project, expected in [
            ("lumen", "2 planned · 0 conflicts"),
            ("orbit", "0 planned · 1 conflicts"),
            ("quartz", "Required offline capability is unavailable"),
            ("ember", "Read failed. No fallback data was used"),
        ]:
            session.js("document.querySelector('[aria-controls=projects]').click()")
            session.wait("return !document.querySelector('#projects').hidden")
            session.js(f"document.querySelector('#projects a[href*=\"projectId={project}\"]').click()")
            session.wait(f"return document.querySelector('#project').textContent === {project!r}")
            session.wait("return !!document.querySelector('#pairs button')")
            assert session.js("return document.querySelector('#inspect').disabled")
            session.js("document.querySelector('#pairs button').click()")
            session.wait("return !document.querySelector('#inspect').disabled")
            session.js("document.querySelector('#inspect').click()")
            session.wait(f"return document.querySelector('#preview [role=status]').textContent.includes({expected!r})")
            if project == "lumen":
                assert session.js("return document.querySelector('#preview').textContent.includes('docs/usage.md')")
            else:
                assert session.js("return !document.querySelector('#preview').textContent.includes('docs/usage.md')")


@contextlib.contextmanager
def serve_dist():
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=ROOT / "crates/vibehub-ui/dist")
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/"
        finally:
            server.shutdown()
            thread.join()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--driver", required=True, help="local WebDriver base URL")
    parser.add_argument("--desktop", type=Path, help="absolute path to the candidate executable")
    parser.add_argument("--base", help="optional dev server URL for browser or Tauri dev mode")
    parser.add_argument("--desktop-fixture", action="store_true", help="expect a freshly seeded real VR project in the candidate's app data")
    parser.add_argument("--fixture-write-test", type=Path, help="run the handoff against an isolated fixture created by verify-atlas-desktop.sh")
    parser.add_argument('--fixture-pair-directory-test', type=Path, help='review a directory exclusion for one isolated VR Pair')
    parser.add_argument('--fixture-exclude-test', type=Path, help='run current-Pair exclude only in an isolated desktop fixture')
    parser.add_argument('--fixture-registration-test', action='store_true', help='register one project only inside a disposable registration fixture')
    parser.add_argument('--fixture-metadata-test', action='store_true', help='edit index metadata only in an isolated fixture')
    parser.add_argument('--fixture-visibility-test', action='store_true', help='hide and restore only an isolated fixture project')
    parser.add_argument('--fixture-relocation-test', action='store_true', help='relocate one project only inside a disposable fixture')
    parser.add_argument('--fixture-hub-unlink-test', action='store_true', help='unlink one Hub record only inside a disposable fixture')
    parser.add_argument('--fixture-hub-create-test', action='store_true', help='create one Hub record only inside a disposable fixture')
    parser.add_argument('--fixture-hub-edit-test', action='store_true', help='edit two Hub records only inside a disposable fixture')
    parser.add_argument('--fixture-hub-profiles-test', action='store_true', help='read shared Hub Profiles in a disposable desktop fixture without VR')
    parser.add_argument('--fixture-profile-create-test', action='store_true', help='create one shared Hub Profile only in a disposable desktop fixture')
    args = parser.parse_args()
    if args.desktop_fixture and not args.desktop:
        parser.error("--desktop-fixture requires --desktop")
    if sum(map(bool, (args.fixture_write_test, args.fixture_exclude_test, args.fixture_pair_directory_test, args.fixture_registration_test, args.fixture_metadata_test, args.fixture_visibility_test, args.fixture_relocation_test, args.fixture_hub_unlink_test, args.fixture_hub_create_test, args.fixture_hub_edit_test, args.fixture_hub_profiles_test, args.fixture_profile_create_test))) > 1:
        parser.error('choose one disposable write test')
    if args.fixture_profile_create_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'profile-create' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'seed-only-vr').is_file()):
        parser.error('Profile create test requires verify-atlas-desktop.sh --profile-create')
    if args.fixture_hub_profiles_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'hub-profiles' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'seed-only-vr').is_file()):
        parser.error('Hub Profiles test requires verify-atlas-desktop.sh --hub-profiles')
    if args.fixture_hub_edit_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'hub-edit' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'candidate/hub-edit-target').is_dir()):
        parser.error('Hub edit test requires verify-atlas-desktop.sh --hub-edit')
    if args.fixture_hub_create_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'hub-create' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'candidate/hub-new-target').is_dir()):
        parser.error('Hub create test requires verify-atlas-desktop.sh --hub-create')
    if args.fixture_hub_unlink_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'hub-unlink' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'candidate/worktree').is_dir()):
        parser.error('Hub unlink test requires verify-atlas-desktop.sh --hub-unlink')
    if args.fixture_relocation_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'relocate' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'candidate/moved/private').is_dir()):
        parser.error('relocation test requires verify-atlas-desktop.sh --relocate')
    if args.fixture_visibility_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'visibility' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'candidate/worktree').is_dir()):
        parser.error('visibility test requires verify-atlas-desktop.sh --visibility')
    if args.fixture_metadata_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'metadata' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'candidate/worktree').is_dir()):
        parser.error('metadata test requires verify-atlas-desktop.sh --metadata')
    if args.fixture_registration_test and not (args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'register' and (Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'candidate/workspace/import-ready').is_dir()):
        parser.error('registration test requires verify-atlas-desktop.sh --register')
    if args.fixture_pair_directory_test and os.environ.get('ATLAS_TEST_MODE') != 'pair-directory':
        parser.error('Pair directory test requires verify-atlas-desktop.sh --pair-directory')
    write_fixture = args.fixture_write_test or args.fixture_exclude_test or args.fixture_pair_directory_test
    if write_fixture and (not args.desktop_fixture or write_fixture.resolve() != Path(os.environ.get('ATLAS_TEST_ROOT', '/nonexistent')) / 'candidate'):
        parser.error('the write test must run inside verify-atlas-desktop.sh with a fresh fixture')
    if args.desktop:
        caps = {"tauri:options": {"application": str(args.desktop.resolve())}}
    else:
        options = {"args": ["--headless", "--lang=en-US"]}
        if binary := os.environ.get("CHROME_BINARY"):
            options["binary"] = binary
        caps = {"browserName": "chrome", "goog:chromeOptions": options}
    session = Session(args.driver.rstrip("/"), caps)
    try:
        if not args.desktop:
            width, height = map(int, os.environ.get('ATLAS_TEST_VIEWPORT', '1280x800').split('x'))
            session.call("POST", "/goog/cdp/execute", {
                "cmd": "Emulation.setDeviceMetricsOverride",
                "params": {"width": width, "height": height, "deviceScaleFactor": 1, "mobile": False},
            })
        if args.desktop:
            # Read the platform-specific origin from the candidate's first page.
            session.wait("return !!document.querySelector('#host-status')")
            base = session.js("return location.href.split('#')[0]")
            if not args.base:
                assert base.startswith(("tauri://localhost", "http://tauri.localhost")), base
            if args.fixture_profile_create_test:
                exercise_profile_create(session, args.base or base, desktop_fixture=True)
            elif args.fixture_hub_profiles_test:
                exercise_hub_profiles(session, args.base or base, desktop_fixture=True)
            elif args.fixture_hub_edit_test:
                exercise_hub_edit(session, args.base or base, desktop_fixture=True)
            elif args.fixture_hub_create_test:
                exercise_hub_create(session, args.base or base, desktop_fixture=True)
            elif args.fixture_hub_unlink_test:
                exercise_hub_unlink(session, args.base or base, desktop_fixture=True)
            elif args.fixture_relocation_test:
                exercise_relocation(session, args.base or base, desktop_fixture=True)
            elif args.fixture_visibility_test:
                exercise_visibility(session, args.base or base, desktop_fixture=True)
            elif args.fixture_metadata_test:
                exercise_metadata(session, args.base or base, desktop_fixture=True)
            elif args.fixture_registration_test:
                exercise_registration(session, args.base or base, desktop_fixture=True)
            elif args.fixture_pair_directory_test:
                exercise_pair_directory_rule(session, args.base or base, args.fixture_pair_directory_test)
            elif args.fixture_exclude_test:
                exercise_exclude(session, args.base or base, args.fixture_exclude_test)
            elif args.fixture_write_test:
                exercise_handoff(session, args.base or base, args.fixture_write_test)
            else:
                smoke(session, args.base or base, desktop=True, desktop_fixture=args.desktop_fixture)
                if args.desktop_fixture and os.environ.get('ATLAS_TEST_MODE') == 'catalog':
                    exercise_catalog(session, args.base or base, desktop_fixture=True)
                    exercise_pair_details(session, args.base or base, desktop_fixture=True)
        elif args.base:
            smoke(session, args.base, desktop=False)
            exercise_handoff(session, args.base)
            exercise_exclude(session, args.base)
            exercise_pair_directory_rule(session, args.base)
            exercise_catalog(session, args.base)
            exercise_pair_details(session, args.base)
            exercise_registration(session, args.base)
            exercise_metadata(session, args.base)
            exercise_visibility(session, args.base)
            exercise_relocation(session, args.base)
            exercise_hub_unlink(session, args.base)
            exercise_hub_create(session, args.base)
            exercise_hub_edit(session, args.base)
            exercise_hub_profiles(session, args.base)
            exercise_profile_create(session, args.base)
        else:
            with serve_dist() as base:
                smoke(session, base, desktop=False)
                exercise_handoff(session, base)
                exercise_exclude(session, base)
                exercise_pair_directory_rule(session, base)
                exercise_catalog(session, base)
                exercise_pair_details(session, base)
                exercise_registration(session, base)
                exercise_metadata(session, base)
                exercise_visibility(session, base)
                exercise_relocation(session, base)
                exercise_hub_unlink(session, base)
                exercise_hub_create(session, base)
                exercise_hub_edit(session, base)
                exercise_hub_profiles(session, base)
                exercise_profile_create(session, base)
    finally:
        session.call("DELETE", "")
    print("Atlas host and read-boundary smoke passed")


if __name__ == "__main__":
    main()
