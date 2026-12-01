#!/usr/bin/env python3
"""Run isolated Python unittest suites concurrently using only the standard library."""
import argparse
from concurrent.futures import ProcessPoolExecutor, as_completed
import io
import os
from pathlib import Path
import sys
import time
import unittest

TESTS = Path(__file__).resolve().parents[1] / 'tests'


def iter_cases(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from iter_cases(item)
        else:
            yield item


def discover_test_ids(modules):
    sys.path.insert(0, str(TESTS))
    suite = unittest.defaultTestLoader.loadTestsFromNames(modules)
    return [case.id() for case in iter_cases(suite)]


def run_case(test_id):
    if str(TESTS) not in sys.path:
        sys.path.insert(0, str(TESTS))
    suite = unittest.defaultTestLoader.loadTestsFromName(test_id)
    stream = io.StringIO()
    result = unittest.TextTestRunner(stream=stream, verbosity=0).run(suite)
    return {
        'ran': result.testsRun,
        'skipped': len(result.skipped),
        'failures': [(str(test), trace) for test, trace in result.failures],
        'errors': [(str(test), trace) for test, trace in result.errors],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('modules', nargs='*', help='Optional test module stems (default: tests/*_test.py)')
    parser.add_argument('--exclude', action='append', default=[], help='Filename or stem to exclude')
    parser.add_argument('--jobs', type=int, default=min(8, os.cpu_count() or 1),
                        help='Worker processes (default: min(8, cpu_count))')
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error('--jobs must be at least 1')
    excluded = {name.removesuffix('.py') for name in args.exclude}
    modules = args.modules or [
        path.stem for path in sorted(TESTS.glob('*_test.py')) if path.stem not in excluded
    ]
    test_ids = discover_test_ids(modules)
    started = time.monotonic()
    workers = min(args.jobs, max(1, len(test_ids)))
    ran = skipped = 0
    problems = []
    if workers == 1:
        outcomes = [run_case(test_id) for test_id in test_ids]
    else:
        outcomes = []
        with ProcessPoolExecutor(max_workers=workers) as pool:
            for future in as_completed(pool.submit(run_case, test_id) for test_id in test_ids):
                outcomes.append(future.result())
    for outcome in outcomes:
        ran += outcome['ran']
        skipped += outcome['skipped']
        problems.extend(outcome['failures'])
        problems.extend(outcome['errors'])
    for test, trace in problems:
        print(f'FAIL: {test}\n{trace}', file=sys.stderr)
    elapsed = time.monotonic() - started
    status = 'FAILED' if problems else 'OK'
    print(f'Ran {ran} Python tests in {elapsed:.2f}s ({workers} workers, skipped={skipped}): {status}')
    raise SystemExit(1 if problems else 0)


if __name__ == '__main__':
    main()
