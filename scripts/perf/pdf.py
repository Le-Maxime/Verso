#!/usr/bin/env python3
"""Isolated Kindle run for a PDF: open time, 24 forward turns and memory.
Reuses the helpers of redraw.py (see README.md for the safety rules)."""
import argparse
import json
import re
import statistics
import time
from pathlib import Path

import redraw
from redraw import Q, app_pid, memory, panel_point, patch_launcher, ready, remote, upload, wait_for

APP = '/mnt/us/verso/pdf-check'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('variant')
    parser.add_argument('binary', type=Path)
    parser.add_argument('--book', type=Path, required=True, help='local PDF (or EPUB for a baseline)')
    parser.add_argument('--probe', type=Path, required=True)
    parser.add_argument('--preload', type=Path, help='probe.so; omit for a binary with the probe linked in')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--orientation', choices=['portrait', 'landscape'], default='portrait')
    parser.add_argument('--dark-mode', action='store_true')
    parser.add_argument('--turns', type=int, default=24)
    args = parser.parse_args()
    redraw.APP = APP
    ready()
    ext = args.book.suffix
    remote(f'rm -rf {APP}/books {APP}/*.state; mkdir -p {APP}/bin/{args.variant} {APP}/books')
    upload(f'{APP}/books/book{ext}', args.book.read_bytes())
    for name, source in [('probe', args.probe), *([('probe.so', args.preload)] if args.preload else []), (args.variant + '/verso', args.binary)]:
        upload(f'{APP}/bin/{name}', source.read_bytes())
    upload(APP + '/launcher.sh', patch_launcher(APP, '/tmp/verso-redraw-launcher').encode())
    run = f'{args.variant}-{time.time_ns()}'
    state, trace = f'{APP}/{run}.state', f'{APP}/{run}.trace'
    remote(f'mkdir -p {state}; chmod 755 {APP}/bin/probe {APP}/bin/{args.variant}/verso')
    settings = {'library_folders': [APP + '/books'], 'library_sort': 'title', 'page_flash': 6,
                'orientation': args.orientation, 'setup_done': True, 'dark_mode': args.dark_mode,
                'typography': {'font': 'Literata', 'size_pt': 10.0, 'spacing': 0, 'alignment': 'book', 'margins': 0}}
    upload(state + '/settings.json', json.dumps(settings).encode())
    wrapper = (f'#!/bin/sh\nexport VERSO_DATA={state}\nexport VERSO_CACHE={APP}/cache\n'
               f'export VERSO_BENCH_TRACE={trace}\nexport RUST_LOG=info,verso=debug,verso::app=trace\n'
               + (f'export LD_PRELOAD={APP}/bin/probe.so\n' if args.preload else '') + f'exec {APP}/bin/{args.variant}/verso\n')
    upload(APP + '/verso', wrapper.encode())
    pid, results = None, {}
    landscape = args.orientation == 'landscape'
    try:
        remote(f'chmod 755 {APP}/verso; : > {APP}/verso.log; setsid sh {APP}/launcher.sh </dev/null >/dev/null 2>&1 &')
        pid = app_pid(f'{APP}/bin/{args.variant}/verso')
        wait_for(f'grep -q "first frame on screen" {APP}/verso.log')
        wait_for(f'grep -q " MARK {pid} process_start$" {trace}', 5)
        remote('sleep 2')
        results['memory_library'] = memory(pid)
        probe = f'VERSO_BENCH_TRACE={trace} {APP}/bin/probe tap {pid}'
        def tap(x, y, label):
            x, y = panel_point(args.orientation, x, y)
            return f'{probe} {x} {y} {label}'
        home = tap(848 if landscape else 636, 1135 if landscape else 1559, 'library')
        remote(f'{tap(1, 1, "prime")}; sleep 2; {home}; sleep 2; : > {APP}/verso.log; '
               f'VERSO_BENCH_TRACE={trace} {APP}/bin/probe mark open_start; {tap(200, 550, "open")}; sleep 6')
        wait_for(f'grep -q "rendered in" {APP}/verso.log', 120)
        remote('sleep 3')
        results['open_log'] = remote(f'grep -E "crop|rendered in|parse|layout" {APP}/verso.log || true')
        results['memory_reader'] = memory(pid)
        forward = (1500, 600) if landscape else (1100, 1000)
        remote(f'VERSO_BENCH_TRACE={trace} {APP}/bin/probe mark turns_start; i=1; '
               f'while [ "$i" -le {args.turns} ]; do {tap(*forward, chr(34) + "turn_$i" + chr(34))}; usleep 850000; i=$((i+1)); done; '
               f'VERSO_BENCH_TRACE={trace} {APP}/bin/probe mark turns_end; sleep 2')
        results['memory_after_turns'] = memory(pid)
        results['trace'] = remote(f'cat {trace}')
        results['render_log'] = remote(f'grep "rendered in" {APP}/verso.log || true')
        results['frames'] = remote(f'grep -E "frame: drawn" {APP}/verso.log | tail -{args.turns * 2}')
        lines = results['trace'].splitlines()
        def at(suffix):
            return next(float(s.split()[0]) for s in lines if s.endswith(suffix))
        updates = [s.split() for s in lines if ' IOCTL ' in s and int(s.split()[3], 16) & 0xffff == 0x462e]
        open_t = at(' open_start')
        results['open_updates'] = [(round(float(u[0]) - open_t, 3), u[-2:]) for u in updates if open_t <= float(u[0]) < at(' turns_start')]
        marks = [float(s.split()[0]) for s in lines if re.search(r' MARK \d+ turn_\d+$', s)]
        latencies = []
        for i, m in enumerate(marks):
            end = marks[i + 1] - .05 if i + 1 < len(marks) else float('inf')
            us = [u for u in updates if m <= float(u[0]) < end]
            latencies.append(round(float(us[0][0]) - m, 3) if us else None)
        results['turn_latency_s'] = latencies
        ok = [x for x in latencies if x is not None]
        if ok:
            results['turn_median_s'] = statistics.median(ok)
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(results, indent=2) + '\n')
        print(json.dumps({k: v for k, v in results.items() if k not in ('trace', 'frames')}, indent=1), flush=True)
    finally:
        if pid:
            remote(f'test "$(readlink /proc/{pid}/exe)" != {APP}/bin/{args.variant}/verso || kill -TERM {pid}')
        wait_for('test ! -e /tmp/verso-redraw-launcher.pid', 20)


if __name__ == '__main__':
    main()
