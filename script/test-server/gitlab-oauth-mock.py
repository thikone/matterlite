#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""A mock GitLab OAuth provider for testing SSO logins (M8 step 3b), run on the test server's VM.

It approves every login at once as one throwaway user, `ssotest`:
  GET  /oauth/authorize  redirects back to the server's `redirect_uri` with a code
  POST /oauth/token      answers an access token for any code
  GET  /api/v4/user      answers the user

It is for the Entry server: a server shows GitLab login only with the licence's OpenID
feature. The browser reaches /oauth/authorize at http://ubuntu:8098, the Entry container the
other two through the Docker gateway (172.18.0.1:8098). Setup and teardown are in
MatterLite-TestServer.md §8; the user it creates is deleted afterwards.
"""

import json
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

USER = {"id": 4242, "username": "ssotest", "email": "ssotest@example.com",
        "name": "Sso Test"}


class Handler(BaseHTTPRequestHandler):
    def reply(self, status, body=None, location=None):
        data = json.dumps(body).encode() if body is not None else b""
        self.send_response(status)
        if location:
            self.send_header("Location", location)
        if body is not None:
            self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        if url.path == "/oauth/authorize":
            query = urllib.parse.parse_qs(url.query)
            back = query["redirect_uri"][0]
            params = urllib.parse.urlencode({"code": "mock-code", "state": query["state"][0]})
            print("authorize: approved, back to", urllib.parse.urlparse(back).path, flush=True)
            self.reply(302, location=back + ("&" if "?" in back else "?") + params)
        elif url.path == "/api/v4/user":
            print("user: answered", USER["username"], flush=True)
            self.reply(200, USER)
        else:
            self.reply(404)

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.path == "/oauth/token":
            print("token: issued", flush=True)
            self.reply(200, {"access_token": "mock-access-token", "token_type": "bearer",
                             "expires_in": 3600})
        else:
            self.reply(404)

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    print("mock GitLab on :8098", flush=True)
    ThreadingHTTPServer(("0.0.0.0", 8098), Handler).serve_forever()
