#!/usr/bin/env python3
"""Hapstore desktop client for the Haps command-line package manager."""
import argparse
import base64
from collections import OrderedDict
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
from concurrent.futures import ThreadPoolExecutor
import sys
import tempfile
import threading

try:
    import tkinter as tk
    from tkinter import font as tkfont, ttk
except ImportError:
    raise SystemExit("Iris App Store requires Python with Tk. Set HAPS_PYTHON to a Tk-enabled Python 3 executable.")


class Haps:
    def __init__(self, binary, home=None):
        self.incomplete = False
        self.search_process = None
        self.cancelled = threading.Event()
        self.args = [binary, '--non-interactive']
        if home is not None:
            self.args.extend(['--home', str(home)])

    def run(self, *args, as_json=True):
        command = [*self.args, *args]
        if as_json:
            command.append('--json')
        result = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True,
                                encoding='utf-8', errors='replace',
                                creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        if result.returncode:
            message = result.stderr.strip() or result.stdout.strip()
            if as_json:
                try:
                    message = json.loads(result.stdout)['error']['message']
                except (KeyError, TypeError, ValueError):
                    pass
            raise RuntimeError(message or f'Haps exited with status {result.returncode}.')
        return json.loads(result.stdout) if as_json else result.stdout.strip()

    def installed(self):
        return {row['identity']: row for row in self.run('list')}

    def stop_search(self):
        self.cancelled.set()
        process = self.search_process
        if process and process.poll() is None:
            process.terminate()

    def browse(self, query, target, progress):
        args = [*self.args, 'search', '--json', '--stream', '--wait-seconds', '10', '--', query]
        rows = []
        self.incomplete = False
        with tempfile.TemporaryFile() as diagnostics, subprocess.Popen(
                args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=diagnostics,
                encoding='utf-8', errors='replace',
                creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0)) as process:
            self.search_process = process
            try:
                if self.cancelled.is_set():
                    self.stop_search()
                for line in process.stdout:
                    snapshot = json.loads(line)
                    if isinstance(snapshot, dict) and 'error' in snapshot:
                        raise RuntimeError(snapshot['error']['message'])
                    rows = [row for row in snapshot if row['package']['target'] == target]
                    progress(rows)
                code = process.wait()
                diagnostics.seek(0)
                detail = diagnostics.read().decode('utf-8', errors='replace')
                self.incomplete = ('results may be incomplete' in detail or 'sources are still pending' in detail
                                   or self.cancelled.is_set())
                if code and not self.cancelled.is_set():
                    raise RuntimeError(detail.strip() or f'Search exited with status {code}.')
            finally:
                self.search_process = None
                if process.poll() is None:
                    process.terminate()
        return rows

    def check_updates(self, installed):
        checks = {}
        for identity, row in installed.items():
            try:
                result = self.run('update', identity, '--check', '--if-current', row['release_id'])
                if result['current']['release_id'] != row['release_id']:
                    raise ValueError('Installed release changed. Refresh the list.')
                checks[identity] = result
            except (OSError, ValueError, RuntimeError) as error:
                checks[identity] = {'status': 'failed', 'message': str(error)}
        return checks


# Catalog labels are user-facing. Haps keeps the full identities for every action.
IDENTIFIER = re.compile(
    r'[0-9a-f]{24,}|(?:npub|nprofile|nevent|note|naddr|nsec|nhash)1[0-9a-z]{12,}'
    r'|\b(?:aarch64|x86_64)-(?:apple|unknown|pc)-[a-z0-9-]+'
    r'|\b(?:https?|wss?|nostr)://|\b(?:com|org|io|dev)\.[a-z][a-z0-9_]*\.[a-z][a-z0-9_.]*',
    re.I,
)


def display_text(text):
    if not text or IDENTIFIER.search(text) or any(c in text for c in ('\u202e', '\x1b')):
        return ''
    return ' '.join(text.split())


def app_name(row):
    package = row['package']
    desktop = (package.get('desktop') or {}).get('name')
    bundle = package.get('app') or ''
    name = display_text(desktop) or display_text(Path(bundle).stem if bundle.endswith('.app') else '')
    if name:
        return name
    words = display_text(package['name']).replace('-', ' ').replace('_', ' ').split()
    return ' '.join(word[:1].upper() + word[1:] for word in words) or 'Unnamed app'


def publisher_name(row):
    label, _, _ = row.get('label', '').partition('/')
    return display_text(label)


def version_name(row):
    version = row['package']['version']
    return display_text(version) or display_text(version.split('+')[0].split('-')[0]) or 'Unspecified'


def evidence(row):
    audits = len(row['audits'])
    parts = [('1 trusted review' if audits == 1 else f'{audits} trusted reviews')
             if audits else 'No trusted reviews yet']
    warnings = len(row['warnings'])
    if warnings:
        parts.append('A trusted reviewer raised a concern' if warnings == 1 else
                     f'{warnings} warnings from trusted reviewers')
    if row['muted']:
        parts.append('You muted this publisher')
    return ' · '.join(parts)


def problem(error):
    message = str(error).lower()
    if 'requires dependency' in message:
        return 'Another installed app needs this one. Remove that app first.'
    if 'release changed' in message or 'no longer installed' in message:
        return 'This app changed since you opened it. Refresh and review it again.'
    if 'warning' in message:
        return 'A trusted reviewer raised a concern about this version.'
    if 'audit' in message or 'attestation' in message:
        return 'This version needs a trusted review before it can be installed.'
    if 'another publisher' in message or 'publisher changed' in message:
        return 'This update comes from a different publisher.'
    if any(word in message for word in ('signature', 'hash mismatch', 'digest', 'checksum')):
        return 'The download could not be verified. Try again later.'
    if 'downgrade' in message:
        return 'A newer version is already installed.'
    if 'space' in message or 'disk full' in message:
        return 'There is not enough free space for this app.'
    if any(word in message for word in ('network', 'download', 'timed out', 'connect')):
        return 'Iris App Store could not reach the download. Check your connection and try again.'
    return 'Iris App Store could not finish. Refresh and try again.'


def rounded(canvas, x, y, width, height, radius, color):
    r, x1, y1 = radius, x + width, y + height
    canvas.create_polygon(x+r,y, x1-r,y, x1,y, x1,y+r, x1,y1-r, x1,y1,
                          x1-r,y1, x+r,y1, x,y1, x,y1-r, x,y+r, x,y,
                          smooth=True, splinesteps=16, fill=color, outline='')


ARTWORK_URL = re.compile(r'https://(cdn\.iris\.to|upload\.iris\.to|cdn\.zapstore\.dev)/([a-f0-9]{64})(?:\.(?:png|webp|jpg|jpeg))?')


def download_artwork(binary, url, edge):
    try:
        result = subprocess.run([binary, 'artwork', url, str(edge)], capture_output=True,
                                stdin=subprocess.DEVNULL, timeout=19,
                                creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        if result.returncode == 0 and result.stdout.startswith(b'\x89PNG\r\n\x1a\n'):
            return result.stdout
    except (OSError, subprocess.TimeoutExpired):
        pass
    return None


class Artwork:
    """Fetch only visible icons and requested screenshots, without blocking Tk."""

    def __init__(self, root, binary, changed):
        self.root, self.binary, self.changed = root, binary, changed
        self.executor = ThreadPoolExecutor(max_workers=3)
        self.pending = {}
        self.data = OrderedDict()
        self.icons = OrderedDict()

    def image(self, url, width, height):
        if not isinstance(url, str) or not ARTWORK_URL.fullmatch(url):
            return None
        key = (url, width, height)
        if key in self.icons:
            self.icons.move_to_end(key)
            return self.icons[key]
        request = (url, 96 if max(width, height) <= 96 else 960)
        if request not in self.data:
            if request not in self.pending and len(self.pending) < 16:
                polling = bool(self.pending)
                self.pending[request] = self.executor.submit(download_artwork, self.binary, *request)
                if not polling:
                    self.root.after(70, self.poll)
            return None
        self.data.move_to_end(request)
        data = self.data[request]
        if data is None:
            return None
        try:
            source = tk.PhotoImage(master=self.root, data=base64.b64encode(data), format='png')
            factor = max((source.width() + width - 1) // width, (source.height() + height - 1) // height)
            result = source.subsample(factor) if factor > 1 else source
        except tk.TclError:
            self.data[request] = None
            return None
        if width <= 96 and height <= 96:
            self.icons[key] = result
            if len(self.icons) > 96:
                self.icons.popitem(last=False)
        return result

    def poll(self):
        finished = [url for url, task in self.pending.items() if task.done()]
        for url in finished:
            self.data[url] = self.pending.pop(url).result()
            if len(self.data) > 16:
                self.data.popitem(last=False)
        if self.pending:
            self.root.after(70, self.poll)
        if finished:
            self.changed()


def tile(canvas, x, y, size, row, family):
    # The same publisher/package always gets the same tile, across its releases.
    colors = [('#c9adeb', '#44305f'), ('#a4d5c7', '#204a42'), ('#f4c49e', '#633b26'),
              ('#b1cef3', '#2c496d'), ('#efafcc', '#623349'), ('#d4d69f', '#474c26')]
    index = hashlib.sha256(row['identity'].encode()).digest()[0] % len(colors)
    base, ink = colors[index]
    name = app_name(row)
    words = re.findall(r'[A-Za-z0-9]+', name)
    letters = ''.join(word[0] for word in words[:2]).upper() or name[:1].upper()
    rounded(canvas, x, y, size, size, size // 4, base)
    canvas.create_text(x + size / 2, y + size / 2, text=letters, fill=ink,
                       font=(family, -round(size * .44), 'bold'))


def brand(canvas):
    # Rasterized at 36px from catalog-web/public/mark.svg. Keep the image alive.
    canvas.brand_image = tk.PhotoImage(data=(
        'iVBORw0KGgoAAAANSUhEUgAAACQAAAAkCAYAAADhAJiYAAAABmJLR0QA/wD/AP+gvaeTAAAEU0lEQVRYhcXYXWwUVRTA8f+5M9Np'
        'ywK17QJSMNqIGBBMjMiHUL8fwAcVFI0aIwpGEx6MIcYnor4S3khE0VcTIBpjgg+IIlZFAhpCEGhLQ6A2UkqXj51dd3pn5/qwHy3t'
        'dHZtoD3JZGd3z+z97bn37p29QkTYtvuUCOuBVcAcYEpU3jgiA/QA7cbIniDIHRiZIMOfuK57TxiyC2i7SYBKcUgpNvm+3zUKZNu1'
        'bSJ8A+a2CcKUCFeM4ZkgyLWXQYXKyO8TjymjUkqZpb7vn1UAYcjOycMAmMYw5AsAKQ7g/ZOHGQpj5EklwouTDSmFiFlvAysrJdYo'
        'm5b6RsCAGAD6c2k87Ufm1zoJptYlMcUpY4CrXi/5/GClptrEcdw0kBgr49U729ix7DXqXQtsXTwC8spn258H2Prrjb39wvKPWb1k'
        'C4GlCAS0gkAgk8/y9f7NHD/5ZRzIU3GYGmVHYrA0lpPng4dXsTA5o5w/p2khax56fxRGK1BuPWtW78CyauJACRX37qy6hkhM+dzW'
        'tDY2lPOT01tvQJQfFWgB3HqmJGbFNUksSIRYDLZGimMKwIiMiSm9VvjQcYLAxGKwApBweHYsRqtCzvhBQjzG1qCGmgglHhPEF6cy'
        'aCDnkVf+2Bhb0+d55fx0ti8WM0ieXHZg/CBPF6b2WJh9nd0cvdBfzj//z1FOdn8XidEKjv2yDT3oxbQI4jhupW5lQXOSe5NNiCr+'
        'MEpIbzrNkfN9mBFXiyhmtywhMXUOoRTGTIjhyuUzXLl0qlJT1YEmMirMsokPu5qkmnmtuHfdgYhBYRBCdF8/mROdmDC6wLWuxZY3'
        'F3GpP8tneztvHqjp3bdJbnoZG40tGougeB5w7eAR/tq8PRK1Ye08tr61GHTIyY4Uv524XBUotstUfT3Nb7wUibHRzHhsEdMXt0Ze'
        '2zzdBR2CztM8za0KAxUqZDVMw7HykRireO42TS3nuzUWr6+9m2l1DisWJUHnQYc8t7KF+bMT9PRl2f1zz6iZWTUIiMXYaGTYYvDe'
        'hvv46J37y5UpPIa88shcWNECOiTtDbLvj74x24tfXDGxGIsAGbaW9V/OjsIMP8LBgIHr0Td1VVbIxGJs0YgZAn3+VRcd3VeZ0VDL'
        '820trFteqMr2vZ0c6UjR2etxqjc9fpDuTyG5DHadisTYaDIXbpw97ccLS8mClgTrHrwddMjh0wN8e+xi/HcvhgLGXFyMDjj34U74'
        '1xuFsfI+HZ98z7Wu6PHQ9bdX7qbui5mqMMB1cRz3DDA/Vu3Y1M4s3hmKQTD4AxmCbPx4ePqBmaTSPoe7rlYLOi2O4+4CNlZ7xS2O'
        'T5UxsnuyFaUwRvYIgOO4PwCPT7LnkNb+owrAsmQjUN1ic0tCUkoVho0CyOVy54yRtSCpycAYw7O+758tgwCCINeulFkG/DSBmoNK'
        'maWlvSEYsYNWCtuufULElLb05hLz7/Z/hsfQlt7uIMj9ODLhP0qlIrb8jTk6AAAAAElFTkSuQmCC'
    ))
    canvas.create_image(18, 18, image=canvas.brand_image)


class ReleaseList(tk.Canvas):
    """Draw only visible rows; a large catalog has the same number of widgets as a small one."""
    row_height = 77

    def __init__(self, parent, app):
        self.app = app
        super().__init__(parent, bg=app.colors['bg'], highlightthickness=0, takefocus=1)
        self.items, self.keys, self.selected_id = [], [], None
        self.bind('<Configure>', lambda _: self.paint())
        self.bind('<Button-1>', self.click)
        self.bind('<MouseWheel>', self.wheel)
        self.bind('<Button-4>', lambda _: self.scroll(-1))
        self.bind('<Button-5>', lambda _: self.scroll(1))
        self.bind('<Up>', lambda _: self.move(-1))
        self.bind('<Down>', lambda _: self.move(1))
        self.bind('<Home>', lambda _: self.move(-len(self.items)))
        self.bind('<End>', lambda _: self.move(len(self.items)))
        self.bind('<FocusIn>', lambda _: self.paint())
        self.bind('<FocusOut>', lambda _: self.paint())
        self.configure(yscrollincrement=25)

    def set_rows(self, rows, states):
        old = self.selected_id
        self.items = rows
        self.keys = [row['release_id'] for row in rows]
        self.states = states
        self.configure(scrollregion=(0, 0, 1, max(1, len(rows) * self.row_height)))
        if old not in self.keys:
            self.selected_id = self.keys[0] if self.keys else None
            self.yview_moveto(0)
        self.paint()

    def selection_set(self, key):
        if key in self.keys:
            self.selected_id = key
            self.app.selection_changed()
            self.paint()

    def click(self, event):
        self.focus_set()
        index = int(self.canvasy(event.y) // self.row_height)
        if 0 <= index < len(self.keys):
            self.selection_set(self.keys[index])

    def move(self, count):
        if self.keys:
            index = self.keys.index(self.selected_id)
            index = max(0, min(len(self.keys)-1, index+count))
            self.selection_set(self.keys[index])
            y, top = index * self.row_height, self.canvasy(0)
            if y < top or y + self.row_height > top + self.winfo_height():
                self.yview_moveto(y / (len(self.keys) * self.row_height))
                self.paint()
        return 'break'

    def wheel(self, event):
        delta = event.delta if sys.platform == 'darwin' else event.delta / 120
        return self.scroll(-int(delta) or (-1 if event.delta > 0 else 1))

    def scroll(self, units):
        self.yview_scroll(units, 'units')
        self.paint()
        return 'break'

    def scrollbar(self, *args):
        self.yview(*args)
        self.paint()

    def fit(self, value, font, width):
        if font.measure(value) <= width:
            return value
        low, high = 0, len(value)
        while low < high:
            mid = (low + high + 1) // 2
            if font.measure(value[:mid] + '…') <= width:
                low = mid
            else:
                high = mid - 1
        return value[:low] + '…'

    def paint(self):
        self.delete('all')
        width = self.winfo_width()
        if width < 40 or not self.items:
            return
        c, app = self.app.colors, self.app
        top = max(0, int(self.canvasy(0) // self.row_height))
        end = min(len(self.items), top + self.winfo_height() // self.row_height + 2)
        for i in range(top, end):
            row = self.items[i]
            key = row['release_id']
            y = i * self.row_height
            if key == self.selected_id:
                rounded(self, 0, y + 2, width - 2, self.row_height - 4, 12, c['select'])
                if self.focus_get() is self:
                    rounded(self, 0, y + 22, 3, 32, 1, c['accent'])
            else:
                self.create_line(73, y+self.row_height-1, width-6, y+self.row_height-1, fill=c['line'])
            app.app_tile(self, 12, y+15, 47, row)
            available = width - 82
            title = self.fit(app_name(row), app.fonts['row'], available)
            self.create_text(73, y+15, text=title, fill=c['text'], anchor='nw', font=app.fonts['row'])
            subtitle = '  ·  '.join(filter(None, (version_name(row), publisher_name(row))))
            self.create_text(73, y+40, text=self.fit(subtitle, app.fonts['small'], available),
                             fill=c['muted'], anchor='nw', font=app.fonts['small'])
            state = self.states.get(key, '')
            if state:
                text_width = app.fonts['small'].measure(state)
                if width - text_width - 24 > 78 + app.fonts['row'].measure(title):
                    self.create_text(width-12, y+18, text=state, anchor='ne',
                                     fill=c['accent'], font=app.fonts['small'])


class Hapstore:
    def __init__(self, root, haps, home=None):
        self.root, self.haps = root, haps
        self.receipts = Path(home) / 'installed.json' if home else None
        self.stamp = self.receipt_stamp()
        self.executor = ThreadPoolExecutor(max_workers=1)
        self.artwork = Artwork(root, haps.args[0], self.artwork_changed)
        self.listing_artwork = OrderedDict()
        self.gallery_refresh = None
        self.busy = False
        self.closing = False
        self.searching = False
        self.snapshot = None
        self.snapshot_lock = threading.Lock()
        self.dialog = None
        self.target = None
        self.installed, self.catalog, self.checks = {}, [], {}
        self.versions, self.chosen = {}, {}
        self.rows = {}
        self.view = tk.StringVar(value='Browse')
        self.term = tk.StringVar()
        self.status = tk.StringVar()
        self.title = tk.StringVar()
        self.details = tk.StringVar()

        root.title('Iris App Store')
        root.minsize(800, 540)
        root.geometry('1050x650')
        self.style = ttk.Style(root)
        background = self.style.lookup('TFrame', 'background') or root.cget('bg')
        dark = sum(root.winfo_rgb(background)) / 3 < 32768
        keys = ('bg', 'rail', 'surface', 'line', 'text', 'muted', 'accent', 'select', 'button', 'button_text')
        self.colors = dict(zip(keys, (
            ('#171619', '#211e23', '#262328', '#373239', '#faf4fa', '#c4b8c5',
             '#edb4dc', '#392d37', '#e7a0d4', '#271527') if dark else
            ('#fcfafc', '#f3eff4', '#f1ecf2', '#ded7df', '#282129', '#695b6b',
             '#82376f', '#f0dfee', '#82376f', '#ffffff'))))
        c = self.colors
        self.family = tkfont.nametofont('TkDefaultFont').actual('family')
        self.fonts = {name: tkfont.Font(root, family=self.family, size=-size, weight=weight)
                      for name, size, weight in [('title', 34, 'bold'), ('brand', 18, 'bold'),
                      ('row', 17, 'bold'), ('name', 24, 'bold'), ('small', 13, 'normal'),
                      ('body', 15, 'normal'), ('label', 13, 'bold')]}
        self.style.theme_use('clam')
        self.style.configure('.', font=self.fonts['body'], foreground=c['text'], background=c['bg'])
        self.style.configure('TButton', background=c['surface'], bordercolor=c['line'],
                             lightcolor=c['surface'], darkcolor=c['surface'], padding=(12, 7))
        self.style.map('TButton', background=[('active', c['select'])],
                       foreground=[('disabled', c['muted'])])
        self.style.configure('Action.TButton', background=c['button'], foreground=c['button_text'],
                             bordercolor=c['button'], lightcolor=c['button'], darkcolor=c['button'])
        self.style.map('Action.TButton', background=[('disabled', c['surface']), ('active', c['accent'])],
                       foreground=[('disabled', c['muted']), ('active', c['button_text'])])
        self.style.configure('Nav.TRadiobutton', background=c['rail'], font=self.fonts['row'],
                             padding=(12, 11), anchor='w')
        self.style.layout('Nav.TRadiobutton', [('Radiobutton.padding', {'sticky': 'nswe',
                          'children': [('Radiobutton.label', {'sticky': 'w'})]})])
        self.style.map('Nav.TRadiobutton', background=[('selected', c['select']), ('active', c['surface'])],
                       foreground=[('selected', c['accent'])])
        self.style.configure('TEntry', fieldbackground=c['surface'], foreground=c['text'],
                             insertcolor=c['text'], bordercolor=c['line'], padding=(8, 8))
        self.style.configure('Vertical.TScrollbar', troughcolor=c['bg'], background=c['line'],
                             bordercolor=c['bg'], arrowcolor=c['muted'], arrowsize=11)

        rail = tk.Frame(root, bg=c['rail'], width=184)
        rail.pack(side='left', fill='y')
        rail.pack_propagate(False)
        identity = tk.Frame(rail, bg=c['rail'])
        identity.pack(fill='x', padx=15, pady=(27, 38))
        logo = tk.Canvas(identity, bg=c['rail'], width=36, height=36, highlightthickness=0)
        logo.pack(side='left')
        brand(logo)
        self.label(identity, 'Iris\nApp Store', 'brand', 'rail').pack(side='left', padx=8)
        self.tabs = []
        for label in ('Browse', 'Installed'):
            tab = ttk.Radiobutton(rail, text=label, variable=self.view, value=label,
                                  command=self.switch_view, style='Nav.TRadiobutton')
            tab.pack(fill='x', padx=12, pady=2)
            self.tabs.append(tab)
        tk.Frame(root, bg=c['line'], width=1).pack(side='left', fill='y')
        area = tk.Frame(root, bg=c['bg'])
        area.pack(side='left', fill='both', expand=True, padx=24, pady=24)
        root.configure(background=c['bg'])
        area.columnconfigure(0, weight=1)
        area.rowconfigure(2, weight=1)
        self.label(area, '', 'title', variable=self.view).grid(row=0, column=0, sticky='w')
        self.tools = tk.Frame(area, bg=c['bg'])
        self.tools.grid(row=1, column=0, sticky='ew', pady=(13, 18))
        self.search_entry = ttk.Entry(self.tools, textvariable=self.term)
        self.search_entry.bind('<Return>', lambda _: self.refresh())
        self.search_button = ttk.Button(self.tools, text='Search', command=self.search_or_stop)
        self.refresh_button = ttk.Button(self.tools, text='Refresh', command=self.refresh)
        self.check_button = ttk.Button(self.tools, text='Check for updates', command=self.check)
        self.scope = self.label(self.tools, 'Apps managed by Haps', 'small', foreground='muted')

        content = tk.Frame(area, bg=c['bg'])
        content.grid(row=2, column=0, sticky='nsew')
        content.columnconfigure(0, weight=3, uniform='column')
        content.columnconfigure(1, weight=2, uniform='column')
        content.rowconfigure(0, weight=1)
        listing = tk.Frame(content, bg=c['bg'])
        listing.grid(row=0, column=0, sticky='nsew', padx=(0, 16))
        self.tree = ReleaseList(listing, self)
        scroll = ttk.Scrollbar(listing, orient='vertical', command=self.tree.scrollbar)

        def scroll_position(first, last):
            if float(first) <= 0 and float(last) >= 1:
                scroll.pack_forget()
            else:
                scroll.pack(side='right', fill='y')
                scroll.set(first, last)
        self.tree.configure(yscrollcommand=scroll_position)
        self.tree.pack(side='left', fill='both', expand=True)

        panel = tk.Frame(content, bg=c['surface'], padx=16, pady=18)
        panel.grid(row=0, column=1, sticky='nsew')
        self.big_icon = tk.Canvas(panel, width=74, height=74, highlightthickness=0, bg=c['surface'])
        self.big_icon.pack(anchor='w')
        self.package_name = self.label(panel, '', 'name', 'surface', variable=self.title)
        self.package_name.pack(anchor='w', fill='x', pady=(12, 2))
        self.subtitle = self.label(panel, '', 'small', 'surface', 'muted')
        self.subtitle.pack(anchor='w')
        self.version_picker = ttk.Combobox(panel, state='readonly', width=14)
        self.version_picker.bind('<<ComboboxSelected>>', self.choose_version)
        self.description = self.label(panel, '', 'body', 'surface')
        self.description.pack(anchor='w', fill='x', pady=(12, 12))
        tk.Frame(panel, bg=c['line'], height=1).pack(fill='x')
        self.identity_label = self.label(panel, '', 'small', 'surface', 'muted')
        self.identity_label.pack(anchor='w', fill='x', pady=(10, 4))
        self.trust_label = self.label(panel, '', 'small', 'surface', variable=self.details)
        self.trust_label.pack(anchor='w', fill='x')
        self.screenshot_button = ttk.Button(panel, text='Screenshots', command=self.show_screenshots)
        self.remove_button = ttk.Button(panel, text='Remove…', command=lambda: self.confirm('Remove'))
        self.main_button = ttk.Button(panel, style='Action.TButton', command=self.primary)
        self.main_button.pack(side='bottom', fill='x', pady=(6, 0))
        self.remove_button.pack(side='bottom', fill='x')
        panel.bind('<Configure>', lambda event: [label.configure(wraplength=max(100, event.width - 34))
                   for label in [self.package_name, self.description, self.identity_label, self.trust_label]])
        self.status_label = self.label(area, '', 'small', foreground='muted', variable=self.status)
        self.status_label.grid(row=3, column=0, sticky='ew', pady=(12, 0))
        area.bind('<Configure>', lambda event: self.status_label.configure(wraplength=max(320, event.width-6)))
        root.protocol('WM_DELETE_WINDOW', self.close)
        self.switch_view()
        if self.receipts:
            root.after(1000, self.watch)
        else:
            root.bind('<FocusIn>', self.on_focus)

    def label(self, parent, text, font, background='bg', foreground='text', variable=None):
        return tk.Label(parent, text=text, textvariable=variable, anchor='w', justify='left',
                        font=self.fonts[font], bg=self.colors[background], fg=self.colors[foreground],
                        borderwidth=0, highlightthickness=0, padx=0, pady=0)

    def receipt_stamp(self):
        if self.receipts:
            try:
                stat = self.receipts.stat()
                return stat.st_mtime_ns, stat.st_size, stat.st_ino
            except OSError:
                pass
        return None

    def watch(self):
        stamp = self.receipt_stamp()
        if stamp != self.stamp and not self.busy and self.dialog is None:
            self.stamp = stamp
            self.refresh(inventory_only=True)
        self.root.after(1000, self.watch)

    def on_focus(self, event):
        if event.widget is self.root and not self.busy and self.dialog is None:
            self.refresh(inventory_only=True)

    def close(self):
        self.closing = True
        if self.searching:
            self.haps.stop_search()
        if self.busy:
            self.status.set('Closing when this change finishes…')
        else:
            self.executor.shutdown(wait=False)
            self.artwork.executor.shutdown(wait=False, cancel_futures=True)
            self.root.destroy()

    def work(self, message, operation, done):
        if self.busy or self.closing:
            return
        self.busy = True
        self.status.set(message)
        self.controls()
        task = self.executor.submit(operation)

        def finish():
            if self.searching:
                with self.snapshot_lock:
                    snapshot, self.snapshot = self.snapshot, None
                if snapshot is not None:
                    self.target, self.installed, self.catalog = snapshot
                    self.render()
                    self.status.set(f"Searching · {len(self.rows)} apps")
            if not task.done():
                self.root.after(60, finish)
                return
            self.busy = self.searching = False
            if self.closing:
                self.close()
                return
            try:
                result = task.result()
                done(result)
            except (OSError, ValueError, TypeError, KeyError, RuntimeError) as error:
                self.status.set(problem(error))
            self.controls()
        self.root.after(10, finish)

    def search_or_stop(self):
        if self.searching:
            self.haps.stop_search()
        else:
            self.refresh()

    def refresh(self, inventory_only=False, notice=None):
        if self.busy:
            return
        browse = self.view.get() == 'Browse' and not inventory_only
        term, known_target = self.term.get().strip(), self.target
        self.searching = browse
        with self.snapshot_lock:
            self.snapshot = None
        self.haps.cancelled.clear()

        def load():
            target = known_target or self.haps.run('target', as_json=False)
            installed = self.haps.installed()

            def publish(rows):
                with self.snapshot_lock:
                    self.snapshot = target, installed, rows

            catalog = self.haps.browse(term, target, publish) if browse else None
            return target, installed, catalog

        def show(result):
            self.target, installed, catalog = result
            self.checks = {identity: check for identity, check in self.checks.items()
                           if identity in installed and check.get('current', {}).get('release_id')
                           == installed[identity]['release_id']}
            self.installed = installed
            if catalog is not None:
                self.catalog = catalog
            self.render()
            if notice:
                self.status.set(notice)
        # Capture before reading so a change during the command causes another refresh.
        self.stamp = self.receipt_stamp()
        self.work('Reading the catalog…' if browse else 'Finding installed apps…', load, show)

    def switch_view(self):
        for widget in self.tools.winfo_children():
            widget.pack_forget()
        if self.view.get() == 'Browse':
            self.search_button.pack(side='right', padx=(6, 0))
            self.search_entry.pack(side='left', fill='x', expand=True)
        else:
            self.check_button.pack(side='right')
            self.refresh_button.pack(side='right', padx=6)
            self.scope.pack(side='left')
        self.render()
        self.refresh()

    def check(self):
        def load():
            installed = self.haps.installed()
            return installed, self.haps.check_updates(installed)

        def show(result):
            self.installed, self.checks = result
            self.render()
            available = sum(c['status'] == 'available' for c in self.checks.values())
            failed = sum(c['status'] == 'failed' for c in self.checks.values())
            self.status.set(f'{available} update' + ('' if available == 1 else 's') +
                            (' available.' if not failed else f' available · {failed} check(s) failed.'))
        self.work('Checking for updates…', load, show)

    def render(self):
        browse = self.view.get() == 'Browse'
        if browse:
            for entry in self.catalog:
                identity = entry['identity']
                self.listing_artwork.pop(identity, None)
                if artwork := entry.get('artwork'):
                    self.listing_artwork[identity] = artwork
                    if len(self.listing_artwork) > 512:
                        self.listing_artwork.popitem(last=False)
        rows = self.catalog if browse else sorted(self.installed.values(),
                                                 key=lambda r: (r['package']['name'], r['publisher']))
        self.versions = {}
        if browse:
            for row in rows:
                self.versions.setdefault(row['identity'], []).append(row)
            rows = [next((r for r in variants if r['release_id'] == self.chosen.get(identity)), variants[0])
                    for identity, variants in self.versions.items()]
        self.rows = {row['release_id']: row for row in rows}
        states = {}
        for key, row in self.rows.items():
            identity = row['identity']
            if browse and identity in self.installed:
                states[key] = ('Installed' if self.installed[identity]['release_id'] == key else 'See Installed')
            elif not browse:
                states[key] = {'current': 'Up to date', 'available': 'Update available',
                               'failed': 'Check failed'}.get(self.checks.get(identity, {}).get('status'), '')
        self.tree.set_rows(rows, states)
        self.selection_changed()
        count = len(rows)
        if browse:
            message = f'{count} app' + ('' if count == 1 else 's')
            if self.haps.incomplete:
                message += ' · Partial results. Search again to refresh.'
            self.status.set(message)
        else:
            self.status.set(f'{count} installed app' + ('' if count == 1 else 's'))

    def choose_version(self, _event):
        identity = self.selected()['identity']
        row = self.versions[identity][self.version_picker.current()]
        self.chosen[identity] = row['release_id']
        self.render()
        self.tree.selection_set(row['release_id'])

    def selected(self):
        return self.rows.get(self.tree.selected_id)

    def app_tile(self, canvas, x, y, size, row):
        artwork = self.listing_artwork.get(row['identity'], {})
        image = self.artwork.image(artwork.get('icon'), size, size)
        if image:
            canvas.create_image(x + size / 2, y + size / 2, image=image)
        else:
            tile(canvas, x, y, size, row, self.family)

    def artwork_changed(self):
        self.tree.paint()
        if row := self.selected():
            self.big_icon.delete('all')
            self.app_tile(self.big_icon, 0, 0, 74, row)
        if self.gallery_refresh:
            self.gallery_refresh()

    def screenshots(self, row):
        artwork = self.listing_artwork.get(row['identity'], {}) if row else {}
        return [url for url in artwork.get('images', []) if ARTWORK_URL.fullmatch(url)]

    def show_screenshots(self):
        row = self.selected()
        images = self.screenshots(row)
        if not images or self.gallery_refresh:
            return
        window = tk.Toplevel(self.root)
        window.title(f'{app_name(row)} screenshots')
        window.transient(self.root)
        width = min(900, max(320, window.winfo_screenwidth() - 80))
        height = min(640, max(260, window.winfo_screenheight() - 140))
        window.geometry(f'{width}x{height + 44}')
        window.resizable(False, False)
        label = ttk.Label(window, anchor='center')
        label.pack(fill='both', expand=True)
        controls = ttk.Frame(window, padding=6)
        controls.pack(side='bottom')
        index = 0

        def display():
            url = images[index]
            if label.image is None:
                label.image = self.artwork.image(url, width, height)
            if label.image:
                label.configure(image=label.image, text='')
            else:
                text = 'Screenshot unavailable' if (url, 960) in self.artwork.data else 'Loading screenshot…'
                label.configure(image='', text=text)
            position.configure(text=f'{index + 1} of {len(images)}')
            previous.state(['!disabled' if index else 'disabled'])
            next_button.state(['!disabled' if index + 1 < len(images) else 'disabled'])

        def move(delta):
            nonlocal index
            target = index + delta
            if 0 <= target < len(images):
                index = target
                label.image = None
                display()

        def close(_event=None):
            self.gallery_refresh = None
            window.destroy()

        label.image = None
        previous = ttk.Button(controls, text='Previous', command=lambda: move(-1))
        next_button = ttk.Button(controls, text='Next', command=lambda: move(1))
        position = ttk.Label(controls, padding=(12, 0))
        previous.pack(side='left')
        position.pack(side='left')
        next_button.pack(side='left')
        window.bind('<Left>', lambda _event: move(-1))
        window.bind('<Right>', lambda _event: move(1))
        window.bind('<Escape>', close)
        window.protocol('WM_DELETE_WINDOW', close)
        self.gallery_refresh = display
        display()

    def selection_changed(self):
        row = self.selected()
        self.big_icon.delete('all')
        self.version_picker.pack_forget()
        self.screenshot_button.pack_forget()
        if row:
            package = row['package']
            self.app_tile(self.big_icon, 0, 0, 74, row)
            if self.screenshots(row):
                self.screenshot_button.pack(anchor='w', after=self.trust_label, pady=(8, 0))
            self.title.set(app_name(row))
            versions = self.versions.get(row['identity'], [])
            if len(versions) > 1:
                self.subtitle.configure(text='Version')
                self.version_picker.configure(values=[version_name(r) for r in versions])
                self.version_picker.current(versions.index(row))
                self.version_picker.pack(after=self.subtitle, fill='x', pady=(4, 0))
            else:
                self.subtitle.configure(text=f"Version {version_name(row)}")
            self.description.configure(text=display_text(package['description'])[:200])
            self.identity_label.configure(text='By ' + publisher_name(row) if publisher_name(row) else 'Publisher name unavailable')
            facts = [evidence(row)]
            check = self.checks.get(row['identity'], {}) if self.view.get() == 'Installed' else {}
            if check.get('status') == 'available':
                candidate = check['release']
                facts.append(f"Update to {version_name(candidate)} · {evidence(candidate)}")
            elif check.get('status') == 'failed':
                facts.append(problem(check['message']))
            self.details.set('\n'.join(facts))
        else:
            self.title.set('No matching apps' if self.view.get() == 'Browse' else 'No installed apps')
            self.subtitle.configure(text='')
            self.description.configure(text='')
            self.identity_label.configure(text='')
            self.details.set('')
        self.controls()

    def controls(self):
        ready = not self.busy and self.dialog is None and not self.closing
        row = self.selected()
        browse = self.view.get() == 'Browse'
        use = lambda widget, permitted: widget.state(['!disabled' if permitted else 'disabled'])
        for widget in [*self.tabs, self.refresh_button, self.search_entry]:
            use(widget, ready)
        self.search_button.configure(text='Stop search' if self.searching else 'Search')
        use(self.search_button, ready or self.searching)
        use(self.check_button, ready and bool(self.installed))
        self.main_button.configure(text='Install…' if browse else 'Update…')
        if browse:
            self.remove_button.pack_forget()
            use(self.main_button, ready and row and row['identity'] not in self.installed)
        else:
            self.remove_button.pack(side='bottom', fill='x')
            use(self.remove_button, ready and row)
            use(self.main_button, ready and row and self.checks.get(row['identity'], {}).get('status') == 'available')

    def primary(self):
        self.confirm('Install' if self.view.get() == 'Browse' else 'Update')

    def confirm(self, action):
        row = self.selected()
        if not row or self.busy or self.dialog is not None:
            return
        current = row
        if action == 'Update':
            row = self.checks[current['identity']]['release']
        dialog = self.dialog = tk.Toplevel(self.root)
        dialog.title(f'{action} app')
        dialog.transient(self.root)
        frame = ttk.Frame(dialog, padding=18)
        frame.pack(fill='both', expand=True)
        version = version_name(row)
        if action == 'Update':
            version = version_name(current) + ' → ' + version
        ttk.Label(frame, text=f"{action} {app_name(row)} {version}?", font='TkHeadingFont').pack(anchor='w')
        if action == 'Remove':
            values = ['This removes the app and its shortcuts from this computer.']
        else:
            publisher = publisher_name(row)
            values = ['By ' + publisher if publisher else 'Publisher name unavailable', evidence(row)]
        ttk.Label(frame, text='\n'.join(values), wraplength=500, justify='left').pack(anchor='w', pady=12)
        buttons = ttk.Frame(frame)
        buttons.pack(anchor='e')

        def dismiss():
            self.dialog = None
            dialog.destroy()
            self.controls()

        def apply():
            dismiss()
            identity = current['identity']
            if action == 'Remove':
                args = ['remove', identity, '--if-current', current['release_id']]
            elif action == 'Update':
                args = ['update', identity, '--if-current', current['release_id'], '--release', row['release_id']]
            else:
                args = ['install', identity, '--version', row['package']['version'], '--release', row['release_id']]

            def perform():
                try:
                    self.haps.run(*args, as_json=action != 'Remove')
                    return {'Remove': 'Removed', 'Update': 'Updated', 'Install': 'Installed'}[action] + ' ' + app_name(row) + '.'
                except (OSError, ValueError, RuntimeError) as error:
                    return problem(error)
            self.checks.pop(identity, None)
            self.work(f"{action} · {app_name(row)}…", perform,
                      lambda message: self.refresh(inventory_only=True, notice=message))

        self.cancel_button = ttk.Button(buttons, text='Cancel', command=dismiss)
        self.cancel_button.pack(side='left', padx=4)
        self.apply_button = ttk.Button(buttons, text=action, command=apply)
        self.apply_button.pack(side='left')
        dialog.protocol('WM_DELETE_WINDOW', dismiss)
        dialog.bind('<Escape>', lambda _: dismiss())
        dialog.grab_set()
        self.cancel_button.focus_set()
        self.controls()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--haps', default='haps', help='Haps CLI executable')
    parser.add_argument('--home', default=os.environ.get('HAPS_HOME'))
    args = parser.parse_args()
    if sys.platform == 'darwin' and tk.TkVersion < 8.6:
        parser.exit(1, "Iris App Store requires Tk 8.6 or newer on macOS. Set HAPS_PYTHON to a Tk-enabled Python 3 executable.\n")
    try:
        root = tk.Tk()
    except tk.TclError as error:
        parser.exit(1, f'Iris App Store could not open a graphical display: {error}\n')
    Hapstore(root, Haps(args.haps, args.home), args.home)
    root.mainloop()


if __name__ == '__main__':
    main()
