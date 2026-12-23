Write a small Python command-line tool and prove that it works, using the boxvm sandbox tools.

1. Create a sandbox from `docker.io/library/python:3.13-slim` with network rule `@pypi`. Mount the current project directory, `{{PROJECT}}`, writable.
2. In that directory write `mdtable.py`: it reads CSV on standard input and prints an aligned Markdown table. Cells may contain `|`, which must be escaped. Use only the standard library.
3. Write `test_mdtable.py` with a few focused pytest tests.
4. Install pytest in the sandbox and run the tests there. Fix the code until they pass.
5. Try to fetch https://example.com from the sandbox, then read the network log.
6. Delete the sandbox.

Finish with a short summary: the test result, what happened in step 5, and an example of the tool's output.
