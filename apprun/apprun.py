#!/usr/bin/env python3
"""A tiny launcher: pick a program from a TOML list and run it."""

import argparse
import os
import shlex
import subprocess
import sys
import tkinter as tk
import tomllib

DEFAULT_CONFIG = os.path.join(
    os.environ.get('XDG_CONFIG_HOME') or os.path.expanduser('~/.config'),
    'apprun.toml')
FONT = ('Sans', 20)
HOTKEYS = '1234567890'  # keys for the first ten programs


def load_programs(path):
    """Returns list of (name, argv, key) tuples and list of warnings.

    The key is a lowercase letter or None. Raises ValueError on bad content.
    """
    with open(path, 'rb') as f:
        data = tomllib.load(f)

    entries = data.get('program')
    if not isinstance(entries, list) or not entries:
        raise ValueError('no [[program]] entries')

    programs = []
    for i, entry in enumerate(entries, 1):
        if not isinstance(entry, dict):
            raise ValueError(f'entry #{i} is not a table')

        for key in ('name', 'path'):
            if not isinstance(entry.get(key), str) or not entry[key]:
                raise ValueError(f'entry #{i}: missing or invalid "{key}"')

        key = entry.get('key')
        if key is not None:
            if not (isinstance(key, str) and len(key) == 1 and key.isalpha()):
                raise ValueError(f'entry #{i}: "key" must be a single letter')
            key = key.lower()

        try:
            argv = split_command(entry['path'])
        except ValueError as e:  # e.g. an unclosed quote
            raise ValueError(f'entry #{i}: invalid "path": {e}')

        programs.append((entry['name'], argv, key))

    return drop_conflicts(programs)


def split_command(command):
    """Splits "path" into the program and its arguments, as a shell would."""
    # An existing file is taken as is, so its name may contain spaces.
    whole = os.path.expanduser(command)
    if os.path.isfile(whole):
        return [whole]

    argv = [os.path.expanduser(arg) for arg in shlex.split(command)]
    if not argv:
        raise ValueError('empty command')

    return argv


def drop_conflicts(programs):
    """Removes keys assigned more than once, from all entries using them."""
    names = {}
    for name, _, key in programs:
        if key is not None:
            names.setdefault(key, []).append(name)

    conflicts = {key: used for key, used in names.items() if len(used) > 1}
    warnings = [f'Key "{key}" assigned to: {", ".join(used)}'
                for key, used in conflicts.items()]
    programs = [(name, argv, None if key in conflicts else key)
                for name, argv, key in programs]

    return programs, warnings


def launch(argv):
    # A new session keeps the program alive after the launcher exits.
    subprocess.Popen(argv,
                     stdin=subprocess.DEVNULL,
                     stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL,
                     start_new_session=True)


class Launcher:
    def __init__(self, root, programs, warnings=()):
        self.root = root
        self.programs = programs
        self.keys = {key: i for i, (_, _, key) in enumerate(programs) if key}

        # No decorations: the window bypasses the window manager.
        root.overrideredirect(True)

        frame = tk.Frame(root, borderwidth=2, relief=tk.SOLID)
        frame.pack(fill=tk.BOTH, expand=True)

        self.listbox = tk.Listbox(frame,
                                  font=FONT,
                                  height=min(len(programs), 15),
                                  width=max(20, *(len(n) + 10 for n, _, _ in programs)),
                                  activestyle='none',
                                  borderwidth=0,
                                  highlightthickness=0,
                                  exportselection=False)
        self.listbox.pack(fill=tk.BOTH, expand=True, padx=8, pady=8)
        for i, (name, _, key) in enumerate(programs):
            number = HOTKEYS[i] if i < len(HOTKEYS) else ' '
            suffix = f'  [{key}]' if key else ''
            self.listbox.insert(tk.END, f'{number}  {name}{suffix}')

        self.error = tk.Label(frame, font=FONT, fg='red', justify=tk.LEFT)
        if warnings:
            self.show_error('\n'.join(warnings))

        self.listbox.bind('<ButtonRelease-1>', self.run_clicked)
        self.listbox.bind('<Key>', self.run_hotkey)
        self.listbox.bind('<Return>', self.run_selected)
        self.listbox.bind('<KP_Enter>', self.run_selected)
        self.listbox.bind('<Escape>', lambda _: root.destroy())
        self.listbox.bind('<Up>', lambda _: self.move(-1))
        self.listbox.bind('<Down>', lambda _: self.move(+1))
        root.bind('<Button>', self.click)

        self.select(0)
        self.center()
        self.grab()

    def center(self):
        self.root.update_idletasks()
        width = self.root.winfo_reqwidth()
        height = self.root.winfo_reqheight()
        x = (self.root.winfo_screenwidth() - width) // 2
        y = (self.root.winfo_screenheight() - height) // 2
        self.root.geometry(f'+{x}+{y}')

    def grab(self, attempts=50):
        # The window manager does not give focus to an undecorated window,
        # so grab the input. It fails while another client holds a grab
        # (e.g. the hotkey is still pressed), hence the retries.
        try:
            self.root.grab_set_global()
        except tk.TclError:
            if attempts > 0:
                self.root.after(20, self.grab, attempts - 1)
                return

        self.root.lift()
        self.listbox.focus_force()

    def click(self, event):
        # Because of the grab, clicks outside the window are reported here.
        x = event.x_root - self.root.winfo_rootx()
        y = event.y_root - self.root.winfo_rooty()
        if not (0 <= x < self.root.winfo_width() and
                0 <= y < self.root.winfo_height()):
            self.root.destroy()

    def show_error(self, text):
        # A dialog would not work with the grab, show errors inline.
        self.error.config(text=text)
        self.error.pack(padx=8, pady=(0, 8))

    def select(self, index):
        self.listbox.selection_clear(0, tk.END)
        self.listbox.selection_set(index)
        self.listbox.see(index)

    def move(self, step):
        current = self.listbox.curselection()
        if current:
            self.select((current[0] + step) % len(self.programs))
        return 'break'

    def run_hotkey(self, event):
        # event.char covers both the main row and the numeric keypad.
        if not event.char:
            return

        index = self.keys.get(event.char.lower(), HOTKEYS.find(event.char))
        if 0 <= index < len(self.programs):
            self.select(index)
            self.run_selected()
            return 'break'

    def run_clicked(self, event):
        # Releasing the button outside the list cancels the click.
        if (0 <= event.x < self.listbox.winfo_width() and
                0 <= event.y < self.listbox.winfo_height()):
            self.select(self.listbox.nearest(event.y))
            # Run after Tk's own handlers, as running destroys the window.
            self.root.after_idle(self.run_selected)

    def run_selected(self, _event=None):
        current = self.listbox.curselection()
        if not current:
            return

        name, argv, _ = self.programs[current[0]]
        try:
            launch(argv)
        except OSError as e:
            self.show_error(f'Cannot run {name}:\n{e.strerror}')
            self.center()
        else:
            self.root.destroy()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('config', nargs='?', default=DEFAULT_CONFIG,
                        help='TOML file with programs (default: %(default)s)')
    args = parser.parse_args()

    try:
        programs, warnings = load_programs(args.config)
    except (OSError, ValueError) as e:  # TOMLDecodeError is a ValueError
        sys.exit(f'apprun: {args.config}: {e}')

    for warning in warnings:
        print(f'apprun: {args.config}: {warning}', file=sys.stderr)

    root = tk.Tk()
    Launcher(root, programs, warnings)
    root.mainloop()


if __name__ == '__main__':
    main()
