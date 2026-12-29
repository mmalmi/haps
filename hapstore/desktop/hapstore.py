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
import shutil
import subprocess
from concurrent.futures import ThreadPoolExecutor
import sys
import tempfile
import threading

try:
    import tkinter as tk
    from tkinter import font as tkfont, ttk
except ImportError:
    tk = tkfont = ttk = None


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
BIDI_CONTROL = re.compile(r'[\u202a-\u202e\u2066-\u2069\x1b]')
AVATAR_URL = re.compile(r'https://[^\s\\#]{1,2040}', re.I)


def display_text(text):
    if not isinstance(text, str) or not text or IDENTIFIER.search(text) or BIDI_CONTROL.search(text):
        return ''
    return ' '.join(text.split())


def display_multiline(text, limit=2000):
    if not isinstance(text, str) or not text or IDENTIFIER.search(text) or BIDI_CONTROL.search(text):
        return ''
    lines = [' '.join(line.split()) for line in text.replace('\r\n', '\n').replace('\r', '\n').split('\n')]
    cleaned = '\n'.join(lines).strip()
    return cleaned[:limit].rstrip()


def app_name(row, listing=None):
    listing = listing if listing is not None else (row.get('listing') or {})
    package = row['package']
    desktop = (package.get('desktop') or {}).get('name')
    bundle = package.get('app') or ''
    name = (display_text(listing.get('name'))
            or display_text(desktop)
            or display_text(Path(bundle).stem if bundle.endswith('.app') else ''))
    if name:
        return name
    words = display_text(package['name']).replace('-', ' ').replace('_', ' ').split()
    return ' '.join(word[:1].upper() + word[1:] for word in words) or 'Unnamed app'


def app_summary(row, listing=None):
    listing = listing if listing is not None else (row.get('listing') or {})
    return display_text(listing.get('summary')) or display_text(row['package'].get('description'))


def app_description(row, listing=None):
    listing = listing if listing is not None else (row.get('listing') or {})
    return display_multiline(listing.get('description')) or display_multiline(row['package'].get('description'))


def publisher_profile(row, cached=None):
    profile = row.get('publisher_profile') if row else None
    if isinstance(profile, dict) and profile:
        return profile
    return cached if isinstance(cached, dict) else {}


def publisher_name(row, cached=None):
    label, _, _ = row.get('label', '').partition('/')
    alias = display_text(label)
    profile_name = display_text(publisher_profile(row, cached).get('name'))
    if alias and not (alias == 'siriusbusiness' and profile_name):
        return alias
    return profile_name or alias


def publisher_picture(row, cached=None):
    url = publisher_profile(row, cached).get('picture')
    if isinstance(url, str) and '@' not in url and AVATAR_URL.fullmatch(url.strip()):
        return url.strip()
    return None


def publisher_about(row, cached=None):
    return display_multiline(publisher_profile(row, cached).get('about'), limit=500)


def social_badge(row):
    """Match @iris/svelte-ui SocialDistanceBadge and catalog-web relationships rules."""
    if not row:
        return None
    distance = row.get('follow_distance')
    muted = bool(row.get('muted'))
    overmuted = bool(row.get('overmuted'))
    friends = len(row.get('followed_by') or [])
    if muted:
        return ('#ff453a', 'muted', 'Muted')
    if distance == 0:
        return ('#0a84ff', 'check', 'You')
    if distance == 1:
        return ('#0a84ff', 'check', 'Following')
    if overmuted:
        return ('#d68b00', 'warning', 'More mutes than follows in your network')
    if distance == 2:
        color = '#d4a017' if friends > 10 else '#8e8e93'
        caption = (f'Followed by {friends} ' + ('person' if friends == 1 else 'people') + ' you follow'
                   if friends else 'Followed by your network')
        return (color, 'check', caption)
    return None


def social_caption(row):
    if not row:
        return ''
    distance = row.get('follow_distance')
    muted = bool(row.get('muted'))
    overmuted = bool(row.get('overmuted'))
    friends = len(row.get('followed_by') or [])
    if muted:
        return 'Muted'
    if distance == 0:
        return 'Your profile'
    if distance == 1:
        if friends:
            return f'Direct connection · followed by {friends} in your network'
        return 'Direct connection in your social graph'
    if overmuted:
        return 'More mutes than follows in your network'
    if friends:
        return f'Followed by {friends} ' + ('person' if friends == 1 else 'people') + ' you follow'
    if distance == 2:
        return 'Followed by your network'
    if isinstance(distance, int) and distance > 2:
        return f'{distance} follow steps away'
    return ''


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


ARTWORK_URL = re.compile(r'htree://nhash1[ac-hj-np-z02-9]{115,117}|https://(cdn\.iris\.to|upload\.iris\.to|cdn\.zapstore\.dev)/([a-f0-9]{64})(?:\.(?:png|webp|jpg|jpeg))?')


def download_artwork(binary, url, edge, avatar=False):
    args = [binary, 'artwork']
    if avatar:
        args.append('--avatar')
    args.extend([url, str(edge)])
    try:
        result = subprocess.run(args, capture_output=True, stdin=subprocess.DEVNULL, timeout=19,
                                creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        if result.returncode == 0 and result.stdout.startswith(b'\x89PNG\r\n\x1a\n'):
            return result.stdout
    except (OSError, subprocess.TimeoutExpired):
        pass
    return None


class Artwork:
    """Fetch visible icons, avatars, and requested screenshots without blocking Tk."""

    def __init__(self, root, binary, changed):
        self.root, self.binary, self.changed = root, binary, changed
        self.executor = ThreadPoolExecutor(max_workers=3)
        self.pending = {}
        self.data = OrderedDict()
        self.icons = OrderedDict()

    def _fetch_photo(self, url, width, height, avatar=False):
        key = ('avatar' if avatar else 'art', url, width, height)
        if key in self.icons:
            self.icons.move_to_end(key)
            return self.icons[key]
        if avatar:
            edge = max(width, height)
            request_edge = 32 if edge <= 32 else (64 if edge <= 64 else 128)
            request = ('avatar', url, request_edge)
        else:
            request = ('art', url, 96 if max(width, height) <= 96 else 960)
        if request not in self.data:
            if request not in self.pending and len(self.pending) < 16:
                polling = bool(self.pending)
                self.pending[request] = self.executor.submit(
                    download_artwork, self.binary, url, request[2], avatar
                )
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
        if width <= 128 and height <= 128:
            self.icons[key] = result
            if len(self.icons) > 128:
                self.icons.popitem(last=False)
        return result

    def image(self, url, width, height):
        if not isinstance(url, str) or not ARTWORK_URL.fullmatch(url):
            return None
        return self._fetch_photo(url, width, height, avatar=False)

    def avatar(self, url, size):
        if not isinstance(url, str) or '@' in url or not AVATAR_URL.fullmatch(url.strip()):
            return None
        return self._fetch_photo(url.strip(), size, size, avatar=True)

    def poll(self):
        finished = [req for req, task in self.pending.items() if task.done()]
        for req in finished:
            self.data[req] = self.pending.pop(req).result()
            if len(self.data) > 48:
                self.data.popitem(last=False)
        if self.pending:
            self.root.after(70, self.poll)
        if finished:
            self.changed()


AVATAR_COLORS = [
    ('#c9adeb', '#44305f'), ('#a4d5c7', '#204a42'), ('#f4c49e', '#633b26'),
    ('#b1cef3', '#2c496d'), ('#efafcc', '#623349'), ('#d4d69f', '#474c26'),
]


def tile(canvas, x, y, size, row, family, listing=None):
    # The same publisher/package always gets the same tile, across its releases.
    index = hashlib.sha256(row['identity'].encode()).digest()[0] % len(AVATAR_COLORS)
    base, ink = AVATAR_COLORS[index]
    name = app_name(row, listing)
    words = re.findall(r'[A-Za-z0-9]+', name)
    letters = ''.join(word[0] for word in words[:2]).upper() or name[:1].upper()
    rounded(canvas, x, y, size, size, size // 4, base)
    canvas.create_text(x + size / 2, y + size / 2, text=letters, fill=ink,
                       font=(family, -round(size * .44), 'bold'))


def draw_social_badge(canvas, cx, cy, diameter, badge, ring_color):
    color, kind, _ = badge
    r = diameter / 2
    ring = max(1.5, diameter * 0.12)
    canvas.create_oval(cx - r - ring, cy - r - ring, cx + r + ring, cy + r + ring,
                       fill=ring_color, outline='')
    canvas.create_oval(cx - r, cy - r, cx + r, cy + r, fill=color, outline='')
    stroke = max(1.5, diameter * 0.16)
    if kind == 'check':
        canvas.create_line(
            cx - r * 0.44, cy + r * 0.04,
            cx - r * 0.10, cy + r * 0.36,
            cx + r * 0.46, cy - r * 0.30,
            fill='#ffffff', width=stroke, capstyle='round', joinstyle='round',
        )
    elif kind == 'warning':
        canvas.create_line(cx, cy - r * 0.42, cx, cy + r * 0.08,
                           fill='#ffffff', width=stroke, capstyle='round')
        dot = max(1.0, stroke * 0.55)
        canvas.create_oval(cx - dot, cy + r * 0.38 - dot, cx + dot, cy + r * 0.38 + dot,
                           fill='#ffffff', outline='')
    elif kind == 'muted':
        d = r * 0.34
        canvas.create_line(cx - d, cy - d, cx + d, cy + d, fill='#ffffff', width=stroke, capstyle='round')
        canvas.create_line(cx + d, cy - d, cx - d, cy + d, fill='#ffffff', width=stroke, capstyle='round')


def draw_publisher_avatar(canvas, x, y, size, pubkey, name, picture, badge, family, ring_color, artwork, keep=None):
    photo = artwork.avatar(picture, size) if picture else None
    if photo is not None:
        if keep is not None:
            keep.append(photo)
        canvas.create_image(x + size / 2, y + size / 2, image=photo)
    else:
        index = hashlib.sha256((pubkey or 'publisher').encode()).digest()[0] % len(AVATAR_COLORS)
        base, ink = AVATAR_COLORS[index]
        canvas.create_oval(x, y, x + size, y + size, fill=base, outline='')
        words = re.findall(r'[A-Za-z0-9]+', name or '')
        letters = ''.join(word[0] for word in words[:2]).upper()
        if letters:
            canvas.create_text(x + size / 2, y + size / 2, text=letters, fill=ink,
                               font=(family, -max(8, round(size * 0.42)), 'bold'))
        else:
            head_r = size * 0.18
            canvas.create_oval(x + size / 2 - head_r, y + size * 0.22,
                               x + size / 2 + head_r, y + size * 0.22 + head_r * 2,
                               fill=ink, outline='')
            body_r = size * 0.28
            canvas.create_oval(x + size / 2 - body_r, y + size * 0.56,
                               x + size / 2 + body_r, y + size * 0.56 + body_r * 1.35,
                               fill=ink, outline='')
    if badge is not None:
        badge_d = max(10, min(22, round(size * 0.44)))
        cx = x + size - badge_d * 0.32
        cy = y + badge_d * 0.34
        draw_social_badge(canvas, cx, cy, badge_d, badge, ring_color)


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


class ReleaseList(tk.Canvas if tk is not None else object):
    """Draw only visible rows; a large catalog has the same number of widgets as a small one."""
    row_height = 82

    def __init__(self, parent, app):
        self.app = app
        super().__init__(parent, bg=app.colors['bg'], highlightthickness=0, takefocus=1)
        self.items, self.keys, self.selected_id = [], [], None
        self.row_images = []
        self.bind('<Configure>', lambda _: self.paint())
        self.bind('<Button-1>', self.click)
        self.bind('<Double-Button-1>', self.double_click)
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

    def double_click(self, event):
        index = int(self.canvasy(event.y) // self.row_height)
        if 0 <= index < len(self.keys):
            self.selection_set(self.keys[index])
            self.app.open_listing(self.items[index])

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
        self.row_images.clear()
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
            selected = key == self.selected_id
            row_bg = c['select'] if selected else c['bg']
            if selected:
                rounded(self, 0, y + 2, width - 2, self.row_height - 4, 12, c['select'])
                if self.focus_get() is self:
                    rounded(self, 0, y + 22, 3, 36, 1, c['accent'])
            else:
                self.create_line(73, y+self.row_height-1, width-6, y+self.row_height-1, fill=c['line'])
            app.app_tile(self, 12, y+17, 48, row, keep=self.row_images)
            available = width - 84
            title = self.fit(app.row_app_name(row), app.fonts['row'], available)
            self.create_text(74, y+15, text=title, fill=c['text'], anchor='nw', font=app.fonts['row'])

            pub = row['publisher']
            cached = app.known_profiles.get(pub)
            pub_name = publisher_name(row, cached)
            pic = publisher_picture(row, cached)
            badge = social_badge(row)
            draw_publisher_avatar(
                self, 74, y + 44, 20, pub, pub_name, pic, badge,
                app.family, row_bg, app.artwork, keep=self.row_images,
            )
            subtitle = '  ·  '.join(filter(None, (pub_name or 'Publisher', version_name(row))))
            self.create_text(102, y+46, text=self.fit(subtitle, app.fonts['small'], max(40, available - 28)),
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
        self.listing_meta = OrderedDict()
        self.known_profiles = {}
        self.known_rows = {}
        self.page_stack = []
        self.page_images = []
        self.panel_images = []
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
        root.minsize(820, 560)
        root.geometry('1080x680')
        self.style = ttk.Style(root)
        background = self.style.lookup('TFrame', 'background') or root.cget('bg')
        dark = sum(root.winfo_rgb(background)) / 3 < 32768
        keys = ('bg', 'rail', 'surface', 'line', 'text', 'muted', 'accent', 'select', 'button', 'button_text',
                'warning_bg', 'warning_fg', 'danger_bg', 'danger_fg')
        self.colors = dict(zip(keys, (
            ('#171619', '#211e23', '#262328', '#373239', '#faf4fa', '#c4b8c5',
             '#edb4dc', '#392d37', '#e7a0d4', '#271527',
             '#3b2d18', '#f5c26b', '#3c1f24', '#ff7b72') if dark else
            ('#fcfafc', '#f3eff4', '#f1ecf2', '#ded7df', '#282129', '#695b6b',
             '#82376f', '#f0dfee', '#82376f', '#ffffff',
             '#fff4dc', '#7a4b00', '#fdeceb', '#9e1c23'))))
        c = self.colors
        self.family = tkfont.nametofont('TkDefaultFont').actual('family')
        self.fonts = {name: tkfont.Font(root, family=self.family, size=-size, weight=weight)
                      for name, size, weight in [('title', 32, 'bold'), ('brand', 18, 'bold'),
                      ('row', 17, 'bold'), ('name', 24, 'bold'), ('subhead', 18, 'bold'),
                      ('small', 13, 'normal'), ('body', 15, 'normal'), ('label', 13, 'bold')]}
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
        self.style.configure('TCheckbutton', background=c['bg'], foreground=c['text'])
        self.style.map('TCheckbutton', background=[('active', c['bg'])], foreground=[('disabled', c['muted'])])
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
        if can_install_linux_standalone():
            self.install_app_button = ttk.Button(
                rail, text='Install to Apps', command=self.install_to_apps
            )
            self.install_app_button.pack(side='bottom', fill='x', padx=12, pady=16)
        else:
            self.install_app_button = None
        tk.Frame(root, bg=c['line'], width=1).pack(side='left', fill='y')
        self.area = area = tk.Frame(root, bg=c['bg'])
        area.pack(side='left', fill='both', expand=True, padx=24, pady=24)
        root.configure(background=c['bg'])
        area.columnconfigure(0, weight=1)
        area.rowconfigure(2, weight=1)
        self.header_label = self.label(area, '', 'title', variable=self.view)
        self.header_label.grid(row=0, column=0, sticky='w')
        self.tools = tk.Frame(area, bg=c['bg'])
        self.tools.grid(row=1, column=0, sticky='ew', pady=(13, 18))
        self.search_entry = ttk.Entry(self.tools, textvariable=self.term)
        self.search_entry.bind('<Return>', lambda _: self.refresh())
        self.search_button = ttk.Button(self.tools, text='Search', command=self.search_or_stop)
        self.refresh_button = ttk.Button(self.tools, text='Refresh', command=self.refresh)
        self.check_button = ttk.Button(self.tools, text='Check for updates', command=self.check)
        self.scope = self.label(self.tools, 'Apps managed by Haps', 'small', foreground='muted')

        self.content = content = tk.Frame(area, bg=c['bg'])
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

        self.publisher_row = tk.Frame(panel, bg=c['surface'], cursor='hand2')
        self.publisher_row.pack(anchor='w', fill='x', pady=(10, 6))
        self.publisher_avatar = tk.Canvas(
            self.publisher_row, width=40, height=40, highlightthickness=0, bg=c['surface'], cursor='hand2'
        )
        self.publisher_avatar.pack(side='left', padx=(0, 10))
        pub_text = tk.Frame(self.publisher_row, bg=c['surface'], cursor='hand2')
        pub_text.pack(side='left', fill='x', expand=True)
        self.identity_label = self.label(pub_text, '', 'small', 'surface', 'accent')
        self.identity_label.configure(cursor='hand2')
        self.identity_label.pack(anchor='w', fill='x')
        self.social_label = self.label(pub_text, '', 'small', 'surface', 'muted')
        self.social_label.configure(cursor='hand2')
        self.social_label.pack(anchor='w', fill='x')
        for widget in (self.publisher_row, self.publisher_avatar, pub_text, self.identity_label, self.social_label):
            widget.bind('<Button-1>', lambda _e: self.open_selected_publisher())

        self.trust_label = self.label(panel, '', 'small', 'surface', variable=self.details)
        self.trust_label.pack(anchor='w', fill='x')
        self.panel_links = tk.Frame(panel, bg=c['surface'])
        self.panel_links.pack(anchor='w', fill='x', pady=(8, 0))
        self.listing_button = ttk.Button(self.panel_links, text='Open listing', command=self.open_listing)
        self.screenshot_button = ttk.Button(self.panel_links, text='Screenshots', command=self.show_screenshots)
        self.remove_button = ttk.Button(panel, text='Remove…', command=lambda: self.confirm('Remove'))
        self.main_button = ttk.Button(panel, style='Action.TButton', command=self.primary)
        self.main_button.pack(side='bottom', fill='x', pady=(6, 0))
        self.remove_button.pack(side='bottom', fill='x')
        panel.bind('<Configure>', lambda event: [
            self.package_name.configure(wraplength=max(100, event.width - 34)),
            self.description.configure(wraplength=max(100, event.width - 34)),
            self.identity_label.configure(wraplength=max(80, event.width - 88)),
            self.social_label.configure(wraplength=max(80, event.width - 88)),
            self.trust_label.configure(wraplength=max(100, event.width - 34)),
        ])

        self.page_container = tk.Frame(area, bg=c['bg'])
        self.page_canvas = tk.Canvas(self.page_container, bg=c['bg'], highlightthickness=0)
        self.page_scroll = ttk.Scrollbar(self.page_container, orient='vertical', command=self.page_canvas.yview)
        self.page_body = tk.Frame(self.page_canvas, bg=c['bg'])
        self.page_window = self.page_canvas.create_window((0, 0), window=self.page_body, anchor='nw')
        self.page_canvas.configure(yscrollcommand=self.page_scroll.set)
        self.page_canvas.pack(side='left', fill='both', expand=True)
        self.page_scroll.pack(side='right', fill='y')
        self.page_body.bind('<Configure>', lambda _e: self.page_canvas.configure(
            scrollregion=self.page_canvas.bbox('all') or (0, 0, 1, 1)
        ))
        self.page_canvas.bind('<Configure>', self._resize_page)
        self.page_canvas.bind('<MouseWheel>', self._page_wheel)
        self.page_canvas.bind('<Button-4>', lambda _e: self.page_canvas.yview_scroll(-2, 'units'))
        self.page_canvas.bind('<Button-5>', lambda _e: self.page_canvas.yview_scroll(2, 'units'))

        self.status_label = self.label(area, '', 'small', foreground='muted', variable=self.status)
        self.status_label.grid(row=3, column=0, sticky='ew', pady=(12, 0))
        area.bind('<Configure>', lambda event: self.status_label.configure(wraplength=max(320, event.width-6)))
        root.bind('<Escape>', self._on_escape)
        root.protocol('WM_DELETE_WINDOW', self.close)
        self.switch_view()
        if self.receipts:
            root.after(1000, self.watch)
        else:
            root.bind('<FocusIn>', self.on_focus)

    def _resize_page(self, event):
        self.page_canvas.itemconfigure(self.page_window, width=max(320, event.width))

    def _page_wheel(self, event):
        delta = event.delta if sys.platform == 'darwin' else event.delta / 120
        self.page_canvas.yview_scroll(-int(delta) or (-1 if event.delta > 0 else 1), 'units')
        return 'break'

    def _on_escape(self, _event=None):
        if self.dialog is None and self.gallery_refresh is None and self.page_stack:
            self.go_back()

    def label(self, parent, text, font, background='bg', foreground='text', variable=None):
        return tk.Label(parent, text=text, textvariable=variable, anchor='w', justify='left',
                        font=self.fonts[font], bg=self.colors[background], fg=self.colors[foreground],
                        borderwidth=0, highlightthickness=0, padx=0, pady=0)

    def row_app_name(self, row):
        return app_name(row, self.listing_meta.get(row['identity']) or row.get('listing'))

    def row_summary(self, row):
        return app_summary(row, self.listing_meta.get(row['identity']) or row.get('listing'))

    def row_description(self, row):
        return app_description(row, self.listing_meta.get(row['identity']) or row.get('listing'))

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
        self.page_stack.clear()
        self._show_split_view()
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

    def _record_metadata(self, entries):
        for entry in entries:
            identity = entry['identity']
            self.known_rows[identity] = entry
            if artwork := entry.get('artwork'):
                self.listing_artwork.pop(identity, None)
                self.listing_artwork[identity] = artwork
                if len(self.listing_artwork) > 512:
                    self.listing_artwork.popitem(last=False)
            if meta := entry.get('listing'):
                self.listing_meta.pop(identity, None)
                self.listing_meta[identity] = meta
                if len(self.listing_meta) > 512:
                    self.listing_meta.popitem(last=False)
            if profile := entry.get('publisher_profile'):
                self.known_profiles[entry['publisher']] = profile

    def render(self):
        browse = self.view.get() == 'Browse'
        self._record_metadata(self.installed.values())
        if browse:
            self._record_metadata(self.catalog)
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
        if self.page_stack:
            self._render_active_page()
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

    def app_tile(self, canvas, x, y, size, row, keep=None):
        artwork = self.listing_artwork.get(row['identity'], {})
        image = self.artwork.image(artwork.get('icon'), size, size)
        if image:
            if keep is not None:
                keep.append(image)
            canvas.create_image(x + size / 2, y + size / 2, image=image)
        else:
            tile(canvas, x, y, size, row, self.family, self.listing_meta.get(row['identity']) or row.get('listing'))

    def _paint_panel_publisher(self, row):
        self.publisher_avatar.delete('all')
        self.panel_images.clear()
        if not row:
            return
        pub = row['publisher']
        cached = self.known_profiles.get(pub)
        draw_publisher_avatar(
            self.publisher_avatar, 2, 2, 36, pub,
            publisher_name(row, cached), publisher_picture(row, cached),
            social_badge(row), self.family, self.colors['surface'], self.artwork,
            keep=self.panel_images,
        )

    def artwork_changed(self):
        self.tree.paint()
        if row := self.selected():
            self.big_icon.delete('all')
            self.app_tile(self.big_icon, 0, 0, 74, row)
            self._paint_panel_publisher(row)
        if self.page_stack:
            self._render_active_page()
        if self.gallery_refresh:
            self.gallery_refresh()

    def screenshots(self, row):
        artwork = self.listing_artwork.get(row['identity'], {}) if row else {}
        return [url for url in artwork.get('images', []) if ARTWORK_URL.fullmatch(url)]

    def show_screenshots(self, row=None, start_index=0):
        row = row or self.selected()
        images = self.screenshots(row)
        if not images or self.gallery_refresh:
            return
        window = tk.Toplevel(self.root)
        window.title(f'{self.row_app_name(row)} screenshots')
        window.transient(self.root)
        width = min(900, max(320, window.winfo_screenwidth() - 80))
        height = min(640, max(260, window.winfo_screenheight() - 140))
        window.geometry(f'{width}x{height + 44}')
        window.resizable(False, False)
        label = ttk.Label(window, anchor='center')
        label.pack(fill='both', expand=True)
        controls = ttk.Frame(window, padding=6)
        controls.pack(side='bottom')
        index = max(0, min(start_index, len(images) - 1))

        def display():
            url = images[index]
            if label.image is None:
                label.image = self.artwork.image(url, width, height)
            if label.image:
                label.configure(image=label.image, text='')
            else:
                text = 'Screenshot unavailable' if ('art', url, 960) in self.artwork.data else 'Loading screenshot…'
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

    def _show_split_view(self):
        self.page_container.grid_remove()
        self.header_label.grid()
        self.tools.grid()
        self.content.grid()

    def _show_page_view(self):
        self.header_label.grid_remove()
        self.tools.grid_remove()
        self.content.grid_remove()
        self.page_container.grid(row=0, column=0, rowspan=3, sticky='nsew')
        self.page_canvas.yview_moveto(0)

    def open_listing(self, row=None):
        row = row or self.selected()
        if not row:
            return
        if row['release_id'] in self.rows:
            self.tree.selection_set(row['release_id'])
        target = ('listing', row['identity'], row['release_id'])
        if not self.page_stack or self.page_stack[-1] != target:
            self.page_stack.append(target)
        self._show_page_view()
        self._render_active_page()

    def open_selected_publisher(self):
        row = self.selected()
        if row:
            self.open_publisher(row['publisher'])

    def open_publisher(self, pubkey):
        if not pubkey:
            return
        target = ('publisher', pubkey)
        if not self.page_stack or self.page_stack[-1] != target:
            self.page_stack.append(target)
        self._show_page_view()
        self._render_active_page()

    def go_back(self):
        if self.page_stack:
            self.page_stack.pop()
        if self.page_stack:
            self._show_page_view()
            self._render_active_page()
        else:
            self._show_split_view()

    def _resolve_listing_row(self, identity, release_id):
        if release_id in self.rows:
            return self.rows[release_id]
        for entry in self.catalog:
            if entry['release_id'] == release_id:
                return entry
        if identity in self.installed and self.installed[identity]['release_id'] == release_id:
            return self.installed[identity]
        return self.known_rows.get(identity)

    def _publisher_rows(self, pubkey):
        found = {}
        for source in (self.installed.values(), self.catalog, self.known_rows.values()):
            for row in source:
                if row['publisher'] == pubkey and row['identity'] not in found:
                    found[row['identity']] = row
        return sorted(found.values(), key=lambda r: self.row_app_name(r).lower())

    def _render_active_page(self):
        for child in self.page_body.winfo_children():
            child.destroy()
        self.page_images.clear()
        if not self.page_stack:
            self._show_split_view()
            return
        page = self.page_stack[-1]
        if page[0] == 'listing':
            row = self._resolve_listing_row(page[1], page[2])
            if row is None:
                self.go_back()
                return
            self._render_listing_page(row)
        elif page[0] == 'publisher':
            self._render_publisher_page(page[1])

    def _back_label(self):
        if len(self.page_stack) > 1:
            prev = self.page_stack[-2]
            if prev[0] == 'publisher':
                return '← Back to publisher'
            if prev[0] == 'listing':
                return '← Back to app'
        return f'← Back to {self.view.get()}'

    def _render_listing_page(self, row):
        c = self.colors
        body = self.page_body
        wrap = max(420, self.page_canvas.winfo_width() - 60)

        nav = tk.Frame(body, bg=c['bg'])
        nav.pack(fill='x', pady=(0, 16))
        ttk.Button(nav, text=self._back_label(), command=self.go_back).pack(side='left')

        hero = tk.Frame(body, bg=c['bg'])
        hero.pack(fill='x', pady=(0, 16))
        icon_canvas = tk.Canvas(hero, width=78, height=78, highlightthickness=0, bg=c['bg'])
        icon_canvas.pack(side='left', padx=(0, 16))
        self.app_tile(icon_canvas, 0, 0, 78, row, keep=self.page_images)
        hero_text = tk.Frame(hero, bg=c['bg'])
        hero_text.pack(side='left', fill='x', expand=True)
        self.label(hero_text, self.row_app_name(row), 'title').pack(anchor='w')
        installed = row['identity'] in self.installed
        meta_parts = [f"Version {version_name(row)}"]
        if installed:
            meta_parts.append('Installed')
        self.label(hero_text, '  ·  '.join(meta_parts), 'small', foreground='muted').pack(anchor='w', pady=(4, 0))

        actions = tk.Frame(hero, bg=c['bg'])
        actions.pack(side='right', anchor='n')
        ready = not self.busy and self.dialog is None and not self.closing
        if installed:
            check = self.checks.get(row['identity'], {})
            if check.get('status') == 'available':
                btn = ttk.Button(actions, text='Update…', style='Action.TButton',
                                 command=lambda r=self.installed[row['identity']]: self.confirm('Update', r))
                btn.state(['!disabled' if ready else 'disabled'])
                btn.pack(side='left', padx=(0, 8))
            rm = ttk.Button(actions, text='Remove…',
                            command=lambda r=self.installed[row['identity']]: self.confirm('Remove', r))
            rm.state(['!disabled' if ready else 'disabled'])
            rm.pack(side='left')
        else:
            btn = ttk.Button(actions, text='Install…', style='Action.TButton',
                             command=lambda r=row: self.confirm('Install', r))
            btn.state(['!disabled' if ready else 'disabled'])
            btn.pack(side='left')

        summary = self.row_summary(row)
        if summary:
            lbl = self.label(body, summary, 'body')
            lbl.configure(wraplength=wrap)
            lbl.pack(anchor='w', fill='x', pady=(0, 14))

        images = self.screenshots(row)
        if images:
            self.label(body, 'Screenshots', 'subhead').pack(anchor='w', pady=(0, 8))
            strip = tk.Frame(body, bg=c['bg'])
            strip.pack(anchor='w', fill='x', pady=(0, 16))
            for idx, url in enumerate(images[:4]):
                card = tk.Frame(strip, bg=c['surface'], padx=6, pady=6, cursor='hand2')
                card.pack(side='left', padx=(0, 10))
                shot = self.artwork.image(url, 260, 180)
                if shot is not None:
                    self.page_images.append(shot)
                    shot_lbl = tk.Label(card, image=shot, bg=c['surface'], cursor='hand2')
                else:
                    msg = 'Screenshot unavailable' if ('art', url, 960) in self.artwork.data else 'Loading screenshot…'
                    shot_lbl = tk.Label(card, text=msg, width=24, height=9, bg=c['surface'],
                                        fg=c['muted'], font=self.fonts['small'], cursor='hand2')
                shot_lbl.pack()
                for w in (card, shot_lbl):
                    w.bind('<Button-1>', lambda _e, r=row, i=idx: self.show_screenshots(r, i))

        full_desc = self.row_description(row)
        if full_desc and full_desc != summary:
            desc_card = tk.Frame(body, bg=c['surface'], padx=16, pady=14)
            desc_card.pack(fill='x', pady=(0, 14))
            lbl = self.label(desc_card, full_desc, 'body', 'surface')
            lbl.configure(wraplength=max(320, wrap - 32))
            lbl.pack(anchor='w', fill='x')

        pub = row['publisher']
        cached = self.known_profiles.get(pub)
        pub_name = publisher_name(row, cached) or 'Publisher name unavailable'
        pub_card = tk.Frame(body, bg=c['surface'], padx=16, pady=14, cursor='hand2')
        pub_card.pack(fill='x', pady=(0, 14))
        self.label(pub_card, 'Publisher', 'label', 'surface', 'muted').pack(anchor='w', pady=(0, 8))
        pub_inner = tk.Frame(pub_card, bg=c['surface'], cursor='hand2')
        pub_inner.pack(fill='x')
        av = tk.Canvas(pub_inner, width=52, height=52, highlightthickness=0, bg=c['surface'], cursor='hand2')
        av.pack(side='left', padx=(0, 12))
        draw_publisher_avatar(
            av, 2, 2, 46, pub, publisher_name(row, cached), publisher_picture(row, cached),
            social_badge(row), self.family, c['surface'], self.artwork, keep=self.page_images,
        )
        info = tk.Frame(pub_inner, bg=c['surface'], cursor='hand2')
        info.pack(side='left', fill='x', expand=True)
        self.label(info, pub_name, 'row', 'surface', 'accent').pack(anchor='w')
        caption = social_caption(row)
        if caption:
            self.label(info, caption, 'small', 'surface', 'muted').pack(anchor='w', pady=(2, 0))
        view_cue = self.label(pub_inner, 'View profile ›', 'small', 'surface', 'accent')
        view_cue.pack(side='right')
        for w in (pub_card, pub_inner, av, info, view_cue, *info.winfo_children()):
            w.configure(cursor='hand2')
            w.bind('<Button-1>', lambda _e, p=pub: self.open_publisher(p))

        trust_card = tk.Frame(body, bg=c['surface'], padx=16, pady=14)
        trust_card.pack(fill='x', pady=(0, 12))
        self.label(trust_card, 'Verification', 'label', 'surface', 'muted').pack(anchor='w', pady=(0, 4))
        self.label(trust_card, evidence(row), 'body', 'surface').pack(anchor='w')

    def _render_publisher_page(self, pubkey):
        c = self.colors
        body = self.page_body
        wrap = max(420, self.page_canvas.winfo_width() - 60)
        pub_rows = self._publisher_rows(pubkey)
        sample = pub_rows[0] if pub_rows else {'publisher': pubkey, 'label': ''}
        cached = self.known_profiles.get(pubkey)
        name = publisher_name(sample, cached)
        picture = publisher_picture(sample, cached)
        about = publisher_about(sample, cached)
        badge = social_badge(sample) if pub_rows else None
        caption = social_caption(sample) if pub_rows else ''

        nav = tk.Frame(body, bg=c['bg'])
        nav.pack(fill='x', pady=(0, 16))
        ttk.Button(nav, text=self._back_label(), command=self.go_back).pack(side='left')

        header = tk.Frame(body, bg=c['surface'], padx=18, pady=18)
        header.pack(fill='x', pady=(0, 18))
        top = tk.Frame(header, bg=c['surface'])
        top.pack(fill='x')
        av = tk.Canvas(top, width=74, height=74, highlightthickness=0, bg=c['surface'])
        av.pack(side='left', padx=(0, 16))
        draw_publisher_avatar(
            av, 3, 3, 66, pubkey, name, picture, badge,
            self.family, c['surface'], self.artwork, keep=self.page_images,
        )
        title_box = tk.Frame(top, bg=c['surface'])
        title_box.pack(side='left', fill='x', expand=True)
        self.label(title_box, name or 'Publisher name unavailable', 'name', 'surface').pack(anchor='w')
        if caption:
            self.label(title_box, caption, 'small', 'surface', 'muted').pack(anchor='w', pady=(4, 0))
        if about:
            bio = self.label(header, about, 'body', 'surface', 'muted')
            bio.configure(wraplength=max(320, wrap - 36))
            bio.pack(anchor='w', fill='x', pady=(14, 0))

        self.label(body, f'Apps ({len(pub_rows)})' if pub_rows else 'Apps', 'subhead').pack(anchor='w', pady=(0, 10))
        if not pub_rows:
            self.label(body, 'No apps from this publisher are currently loaded.', 'body', foreground='muted').pack(anchor='w')
            return
        for row in pub_rows:
            card = tk.Frame(body, bg=c['surface'], padx=14, pady=12, cursor='hand2')
            card.pack(fill='x', pady=(0, 8))
            icon = tk.Canvas(card, width=48, height=48, highlightthickness=0, bg=c['surface'], cursor='hand2')
            icon.pack(side='left', padx=(0, 12))
            self.app_tile(icon, 0, 0, 48, row, keep=self.page_images)
            info = tk.Frame(card, bg=c['surface'], cursor='hand2')
            info.pack(side='left', fill='x', expand=True)
            title_row = tk.Frame(info, bg=c['surface'], cursor='hand2')
            title_row.pack(fill='x')
            self.label(title_row, self.row_app_name(row), 'row', 'surface').pack(side='left')
            state = 'Installed' if row['identity'] in self.installed else version_name(row)
            self.label(title_row, state, 'small', 'surface', 'accent' if row['identity'] in self.installed else 'muted').pack(side='right')
            summary = self.row_summary(row)
            if summary:
                desc = self.label(info, summary[:180], 'small', 'surface', 'muted')
                desc.configure(wraplength=max(260, wrap - 120))
                desc.pack(anchor='w', pady=(3, 0))
            for w in (card, icon, info, title_row, *title_row.winfo_children(), *info.winfo_children()):
                w.configure(cursor='hand2')
                w.bind('<Button-1>', lambda _e, r=row: self.open_listing(r))

    def selection_changed(self):
        row = self.selected()
        self.big_icon.delete('all')
        self.publisher_avatar.delete('all')
        self.panel_images.clear()
        self.version_picker.pack_forget()
        self.listing_button.pack_forget()
        self.screenshot_button.pack_forget()
        if row:
            self.app_tile(self.big_icon, 0, 0, 74, row)
            self.listing_button.pack(side='left', padx=(0, 6))
            if self.screenshots(row):
                self.screenshot_button.pack(side='left')
            self.title.set(self.row_app_name(row))
            versions = self.versions.get(row['identity'], [])
            if len(versions) > 1:
                self.subtitle.configure(text='Version')
                self.version_picker.configure(values=[version_name(r) for r in versions])
                self.version_picker.current(versions.index(row))
                self.version_picker.pack(after=self.subtitle, fill='x', pady=(4, 0))
            else:
                self.subtitle.configure(text=f"Version {version_name(row)}")
            self.description.configure(text=self.row_summary(row)[:200])
            cached = self.known_profiles.get(row['publisher'])
            name = publisher_name(row, cached)
            self.identity_label.configure(text='By ' + name if name else 'Publisher name unavailable')
            self.social_label.configure(text=social_caption(row))
            self._paint_panel_publisher(row)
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
            self.social_label.configure(text='')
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

    def confirm(self, action, target_row=None):
        row = target_row or self.selected()
        if not row or self.busy or self.dialog is not None:
            return
        current = row
        check = self.checks.get(current['identity'], {}) if action == 'Update' else {}
        if action == 'Update':
            row = check['release']
        minimum_attestations = max(1, int(check.get('minimum_attestations', 1))) if action == 'Update' else 1
        has_warnings = bool(row.get('warnings'))
        is_muted = bool(row.get('muted'))
        has_audits = len(row.get('audits') or []) >= minimum_attestations
        inherited = (action == 'Update' and check.get('inherit_unaudited') is True
                     and minimum_attestations == 1 and not has_audits and not is_muted and not has_warnings)
        can_skip_audit = (
            not inherited and
            action in ('Install', 'Update')
            and not has_audits
            and not has_warnings
            and not is_muted
            and minimum_attestations == 1
        )
        c = self.colors
        dialog = self.dialog = tk.Toplevel(self.root)
        dialog.title(f'{action} app')
        dialog.transient(self.root)
        dialog.configure(background=c['bg'])
        frame = ttk.Frame(dialog, padding=18)
        frame.pack(fill='both', expand=True)
        version = version_name(row)
        if action == 'Update':
            version = version_name(current) + ' → ' + version
        ttk.Label(frame, text=f"{action} {self.row_app_name(row)} {version}?", font='TkHeadingFont').pack(anchor='w')
        if action == 'Remove':
            values = ['This removes the app and its shortcuts from this computer.']
        else:
            publisher = publisher_name(row, self.known_profiles.get(row['publisher']))
            values = ['By ' + publisher if publisher else 'Publisher name unavailable', evidence(row)]
        ttk.Label(frame, text='\n'.join(values), wraplength=500, justify='left').pack(anchor='w', pady=12)

        self.unaudited_var = None
        self.unaudited_check = None
        if action in ('Install', 'Update'):
            if is_muted or has_warnings:
                banner = tk.Frame(frame, bg=c['danger_bg'], padx=12, pady=10)
                banner.pack(fill='x', pady=(0, 12))
                note = ('You muted this publisher. Iris App Store blocks muted publishers.'
                        if is_muted else
                        'A trusted reviewer warned against this version. Iris App Store does not bypass active warnings.')
                tk.Label(banner, text=note, wraplength=476, justify='left', anchor='w',
                         font=self.fonts['small'], bg=c['danger_bg'], fg=c['danger_fg']).pack(anchor='w', fill='x')
            elif inherited:
                ttk.Label(frame, text='Both versions are unaudited. Your current settings allow this update.',
                          wraplength=476).pack(anchor='w', pady=(0, 12))
            elif can_skip_audit:
                banner = tk.Frame(frame, bg=c['warning_bg'], padx=12, pady=10)
                banner.pack(fill='x', pady=(0, 10))
                note = 'Warning: No one in your network has audited this version yet. Only continue if you trust this publisher.'
                tk.Label(banner, text=note, wraplength=476, justify='left', anchor='w',
                         font=self.fonts['small'], bg=c['warning_bg'], fg=c['warning_fg']).pack(anchor='w', fill='x')
                self.unaudited_var = tk.BooleanVar(value=False)
                verb = 'Install' if action == 'Install' else 'Update'
                self.unaudited_check = ttk.Checkbutton(
                    frame,
                    text=f'{verb} without audit (also allows unaudited updates by default)',
                    variable=self.unaudited_var,
                )
                self.unaudited_check.pack(anchor='w', pady=(0, 12))
            elif not has_audits:
                banner = tk.Frame(frame, bg=c['warning_bg'], padx=12, pady=10)
                banner.pack(fill='x', pady=(0, 12))
                note = 'This app requires multiple trusted reviews before updating.'
                tk.Label(banner, text=note, wraplength=476, justify='left', anchor='w',
                         font=self.fonts['small'], bg=c['warning_bg'], fg=c['warning_fg']).pack(anchor='w', fill='x')

        buttons = ttk.Frame(frame)
        buttons.pack(anchor='e')

        def dismiss():
            self.unaudited_var = None
            self.unaudited_check = None
            self.dialog = None
            dialog.destroy()
            self.controls()

        def apply():
            skip_audit = bool(can_skip_audit and self.unaudited_var is not None and self.unaudited_var.get())
            dismiss()
            identity = current['identity']
            if action == 'Remove':
                args = ['remove', identity, '--if-current', current['release_id']]
            elif action == 'Update':
                args = ['update', identity, '--if-current', current['release_id'], '--release', row['release_id']]
            else:
                args = ['install', identity, '--version', row['package']['version'], '--release', row['release_id']]
            if skip_audit:
                args.append('--allow-unaudited')

            def perform():
                try:
                    self.haps.run(*args, as_json=action != 'Remove')
                    verb = {'Remove': 'Removed', 'Update': 'Updated', 'Install': 'Installed'}[action]
                    suffix = ' (unaudited).' if skip_audit or inherited else '.'
                    return f'{verb} {self.row_app_name(row)}{suffix}'
                except (OSError, ValueError, RuntimeError) as error:
                    return problem(error)
            self.checks.pop(identity, None)
            self.work(f"{action} · {self.row_app_name(row)}…", perform,
                      lambda message: self.refresh(inventory_only=True, notice=message))

        self.cancel_button = ttk.Button(buttons, text='Cancel', command=dismiss)
        self.cancel_button.pack(side='left', padx=4)
        apply_label = f'{action} unaudited' if can_skip_audit else action
        self.apply_button = ttk.Button(buttons, text=apply_label, command=apply)
        self.apply_button.pack(side='left')

        def sync_apply_button():
            if can_skip_audit:
                enabled = bool(self.unaudited_var is not None and self.unaudited_var.get())
                self.apply_button.state(['!disabled' if enabled else 'disabled'])

        if self.unaudited_check is not None:
            self.unaudited_check.configure(command=sync_apply_button)
            sync_apply_button()
        elif action in ('Install', 'Update') and (is_muted or has_warnings or (not has_audits and not inherited)):
            self.apply_button.state(['disabled'])
        dialog.protocol('WM_DELETE_WINDOW', dismiss)
        dialog.bind('<Escape>', lambda _: dismiss())
        dialog.grab_set()
        self.cancel_button.focus_set()
        self.controls()

    def install_to_apps(self):
        try:
            entry = install_linux_standalone()
        except (OSError, ValueError) as error:
            self.status.set(f'Could not install launcher: {error}')
            return
        if self.install_app_button is not None:
            self.install_app_button.pack_forget()
            self.install_app_button = None
        self.status.set(f'Added Iris App Store to your applications menu ({entry.name}).')


def linux_data_dir():
    raw = os.environ.get('XDG_DATA_HOME')
    if raw and os.path.isabs(raw):
        return Path(raw)
    return Path.home() / '.local/share'


def desktop_exec_arg(text):
    quoted = ''.join(('\\' if c in '\\"`$' else '') + ('%%' if c == '%' else c) for c in text)
    return '"' + quoted.replace('\\', '\\\\') + '"'


def standalone_bundle_dir():
    root = Path(__file__).resolve().parent
    launcher = root / 'iris-app-store'
    if launcher.is_file() and (root / 'runtime').is_dir():
        return root
    return None


def can_install_linux_standalone():
    if not sys.platform.startswith('linux'):
        return False
    bundle = standalone_bundle_dir()
    if bundle is None:
        return False
    entry = linux_data_dir() / 'applications' / 'haps-iris-app-store.desktop'
    return not entry.exists() and not entry.is_symlink()


def install_linux_standalone(bundle=None, data_dir=None):
    bundle = Path(bundle).resolve() if bundle is not None else standalone_bundle_dir()
    if bundle is None or not (bundle / 'iris-app-store').is_file():
        raise ValueError('Standalone Iris App Store directory not found.')
    data_dir = Path(data_dir) if data_dir is not None else linux_data_dir()
    if not data_dir.is_absolute():
        raise ValueError('XDG_DATA_HOME must be an absolute path.')
    apps_dir = data_dir / 'applications'
    entry = apps_dir / 'haps-iris-app-store.desktop'
    if entry.is_symlink():
        raise ValueError('Existing desktop entry is a symlink.')
    if entry.exists():
        lines = entry.read_text(encoding='utf-8', errors='replace').splitlines()
        if len(lines) < 2 or lines[1] != '# Managed by Haps installer':
            raise ValueError('Existing desktop entry was modified outside Haps.')
    target_dir = data_dir / 'iris-app-store'
    data_dir.mkdir(parents=True, exist_ok=True)
    if bundle != target_dir.resolve():
        staged = Path(tempfile.mkdtemp(prefix='.iris-app-store-', dir=data_dir))
        backup = None
        try:
            shutil.copytree(bundle, staged / 'app', symlinks=True)
            new_app = staged / 'app'
            if target_dir.exists() or target_dir.is_symlink():
                backup = Path(tempfile.mkdtemp(prefix='.iris-app-store-old-', dir=data_dir))
                target_dir.rename(backup / 'app')
            new_app.rename(target_dir)
        except Exception:
            if backup is not None and (backup / 'app').exists() and not target_dir.exists():
                (backup / 'app').rename(target_dir)
            raise
        finally:
            shutil.rmtree(staged, ignore_errors=True)
            if backup is not None:
                shutil.rmtree(backup, ignore_errors=True)
    icon_value = 'system-software-install'
    icon_src = target_dir / 'iris-app-store.png'
    if icon_src.is_file() and not icon_src.is_symlink():
        icons_dir = data_dir / 'icons/hicolor/256x256/apps'
        icons_dir.mkdir(parents=True, exist_ok=True)
        icon_dest = icons_dir / 'iris-app-store.png'
        if not icon_dest.is_symlink():
            fd, tmp_icon = tempfile.mkstemp(prefix='.iris-app-store-', dir=icons_dir)
            os.close(fd)
            try:
                shutil.copyfile(icon_src, tmp_icon)
                os.chmod(tmp_icon, 0o644)
                os.replace(tmp_icon, icon_dest)
                icon_value = str(icon_dest).replace('\\', '\\\\')
            finally:
                if os.path.exists(tmp_icon):
                    os.unlink(tmp_icon)
    apps_dir.mkdir(parents=True, exist_ok=True)
    content = (
        '[Desktop Entry]\n'
        '# Managed by Haps installer\n'
        'Type=Application\n'
        'Name=Iris App Store\n'
        'Comment=Find, install, and update apps with Haps\n'
        f'Exec={desktop_exec_arg(str(target_dir / "iris-app-store"))}\n'
        f'Icon={icon_value}\n'
        'Terminal=false\n'
        'Categories=System;PackageManager;\n'
    )
    fd, tmp_entry = tempfile.mkstemp(prefix='.haps-iris-app-store-', dir=apps_dir)
    try:
        with os.fdopen(fd, 'w', encoding='utf-8', newline='\n') as file:
            file.write(content)
        os.chmod(tmp_entry, 0o644)
        os.replace(tmp_entry, entry)
    finally:
        if os.path.exists(tmp_entry):
            os.unlink(tmp_entry)
    return entry


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--haps', default='haps', help='Haps CLI executable')
    parser.add_argument('--home', default=os.environ.get('HAPS_HOME'))
    args = parser.parse_args()
    if tk is None:
        parser.exit(1, "Iris App Store requires Python with Tk. Set HAPS_PYTHON to a Tk-enabled Python 3 executable.\n")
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
