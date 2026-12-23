// Uses the HTTP API with the standard library only.
//
//	BOXVM_TOKEN=... boxvm serve
//	BOXVM_TOKEN=... go run .
package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"net/url"
	"os"
	"strings"
)

func env(key, fallback string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return fallback
}

// call sends body (raw bytes, or anything else as JSON) and decodes the reply into out.
func call(method, path string, body, out any) error {
	var data []byte
	var err error
	if raw, ok := body.([]byte); ok {
		data = raw
	} else if body != nil {
		if data, err = json.Marshal(body); err != nil {
			return err
		}
	}
	req, err := http.NewRequest(method, env("BOXVM_URL", "http://127.0.0.1:7777")+"/api"+path, bytes.NewReader(data))
	if err != nil {
		return err
	}
	req.Header.Set("Authorization", "Bearer "+os.Getenv("BOXVM_TOKEN"))
	req.Header.Set("Content-Type", "application/json")
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer res.Body.Close()
	reply, err := io.ReadAll(res.Body)
	if err != nil {
		return err
	}
	if res.StatusCode >= 300 {
		return fmt.Errorf("%s %s: %s", method, path, reply)
	}
	if out != nil {
		return json.Unmarshal(reply, out)
	}
	return nil
}

type result struct {
	Stdout, Stderr string
	Code           int
}

func run(sandbox, command string) (r result, err error) {
	err = call("POST", sandbox+"/exec", map[string]any{"command": []string{"sh", "-c", command}}, &r)
	return
}

func example() (err error) {
	name := fmt.Sprintf("go-example-%d", os.Getpid())
	sandbox := "/sandboxes/" + name
	spec := map[string]any{"name": name, "image": "docker.io/library/alpine:3.22", "memory": "512M", "allow": []string{"example.com:443"}}
	if err := call("POST", "/sandboxes", spec, nil); err != nil {
		return err
	}
	defer func() {
		if e := call("DELETE", sandbox, nil, nil); err == nil {
			err = e
		}
	}()

	script := []byte("echo Hello from $(uname -sr)\n")
	if err := call("PUT", sandbox+"/files?path="+url.QueryEscape("/work/hello.sh"), script, nil); err != nil {
		return err
	}
	hello, err := run(sandbox, "sh /work/hello.sh")
	if err != nil {
		return err
	}
	if hello.Code != 0 {
		return fmt.Errorf("exit code %d: %s", hello.Code, hello.Stderr)
	}
	fmt.Println(strings.TrimSpace(hello.Stdout))

	if _, err := run(sandbox, "wget -T5 -qO- https://example.com; wget -T5 -qO- https://example.org"); err != nil {
		return err
	}
	var entries []struct{ Verdict, Host string }
	if err := call("GET", sandbox+"/net/log", nil, &entries); err != nil {
		return err
	}
	for _, e := range entries {
		fmt.Println(e.Verdict, e.Host)
	}
	return nil
}

func main() {
	if err := example(); err != nil {
		log.Fatal(err)
	}
}
