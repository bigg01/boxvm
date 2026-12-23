import subprocess
import sys
from pathlib import Path

SCRIPT = Path(__file__).with_name("mdtable.py")


def run(data):
    """Run the tool the way a user does."""
    return subprocess.run([sys.executable, SCRIPT], input=data, capture_output=True)


def output(data):
    result = run(data)
    assert result.returncode == 0, result.stderr
    return result.stdout.decode()


def test_columns_are_aligned():
    assert output(b"name,qty\napple,5\nfig,12\n") == (
        "| name  | qty |\n"
        "| ----- | --- |\n"
        "| apple | 5   |\n"
        "| fig   | 12  |\n"
    )


def test_pipe_is_escaped_and_counts_towards_the_width():
    assert output(b"cmd\na|b\n") == "| cmd  |\n| ---- |\n| a\\|b |\n"


def test_quoted_comma_and_newline_stay_in_one_cell():
    assert "| x, y | 1<br>2 |" in output(b'a,b\n"x, y","1\n2"\n')


def test_short_rows_are_padded():
    assert output(b"a,b\n1\n").splitlines()[2] == "| 1   |     |"


def test_byte_order_mark_is_dropped_and_empty_input_is_empty():
    assert output(b"\xef\xbb\xbfa\n").startswith("| a ")
    assert output(b"") == ""


def test_invalid_input_is_reported():
    for data in (b"\xff\xfe\x00", b'a,"open\n'):
        result = run(data)
        assert result.returncode == 1
        assert result.stderr.startswith(b"mdtable: invalid input")
