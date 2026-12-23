#!/usr/bin/env python3
"""Read CSV on standard input and print an aligned Markdown table.

Usage: python mdtable.py < data.csv
"""

import csv
import io
import sys


def clean(cell):
    """Make a value safe inside a table cell."""
    return "<br>".join(cell.strip().splitlines()).replace("|", r"\|")


def table(rows):
    """Format rows as Markdown; the first row is the header."""
    rows = [[clean(cell) for cell in row] for row in rows if row]
    if not rows:
        return ""
    columns = max(map(len, rows))
    rows = [row + [""] * (columns - len(row)) for row in rows]
    # Markdown needs at least three dashes to be portable.
    widths = [max(3, *map(len, column)) for column in zip(*rows)]
    rows.insert(1, ["-" * width for width in widths])
    return "".join(
        "| " + " | ".join(c.ljust(w) for c, w in zip(row, widths)) + " |\n" for row in rows
    )


def main():
    try:
        # utf-8-sig drops the byte order mark that Excel adds.
        text = sys.stdin.buffer.read().decode("utf-8-sig")
        output = table(csv.reader(io.StringIO(text, newline=""), strict=True))
    except (UnicodeDecodeError, csv.Error) as error:
        sys.exit(f"mdtable: invalid input: {error}")
    sys.stdout.buffer.write(output.encode())


if __name__ == "__main__":
    main()
