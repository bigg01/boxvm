"""pip install -e sdk/python && python examples/python/main.py"""

from boxvm import Boxvm

with Boxvm() as boxvm, boxvm.create("docker.io/library/alpine:3.22", allow=["example.com:443"], memory="512M") as sandbox:
    sandbox.write_file("/work/hello.sh", "echo Hello from $(uname -sr)\n")
    print(sandbox.run("sh /work/hello.sh", check=True).stdout, end="")

    sandbox.run("wget -T5 -qO- https://example.com; wget -T5 -qO- https://example.org")
    for entry in sandbox.network_log():
        print(entry["verdict"], entry["host"])
