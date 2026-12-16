#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""A test integration for interactive dialogs (M7 step 6), run on the test server's VM.

It listens on localhost:8099 for:
  POST /command  a slash command (`/mldialog`): opens the dialog with the command's trigger
  POST /action   a message attachment button: opens the dialog with the button's trigger
  POST /submit   the dialog's submission: "taken" as the name is refused with a field error,
                 anything else (or a cancel) is answered with an ephemeral summary
  POST /menu     a message attachment menu (of users or channels, M7 step 6b): answered
                 with an ephemeral "Picked …" naming the selected option

Setup and teardown are in MatterLite-TestServer.md §12. Run it with the credentials sourced:
  set -a; . ~/mm-test-server/credentials.env; set +a
  python3 dialog-integration.py
The tokens are read from the environment and never printed.
"""

import json
import os
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

API = "http://localhost:8065/api/v4"
SELF = "http://localhost:8099"
TOKEN = os.environ["MM_ADMIN_TOKEN"]

DIALOG = {
    "callback_id": "matterlite-test",
    "title": "Report an incident",
    "introduction_text": "A test dialog from the MatterLite test integration.",
    "submit_label": "Report",
    "notify_on_cancel": True,
    "state": "state-42",
    "elements": [
        {"display_name": "Name", "name": "name", "type": "text", "min_length": 2,
         "max_length": 40, "placeholder": "Short name", "help_text": "\"taken\" is refused."},
        {"display_name": "Count", "name": "count", "type": "text", "subtype": "number",
         "default": "1"},
        {"display_name": "Details", "name": "details", "type": "textarea", "optional": True},
        {"display_name": "Severity", "name": "severity", "type": "radio",
         "options": [{"text": "Low", "value": "low"}, {"text": "High", "value": "high"}],
         "default": "low"},
        {"display_name": "Owner", "name": "owner", "type": "select", "data_source": "users",
         "optional": True},
        {"display_name": "Channel", "name": "channel", "type": "select",
         "data_source": "channels", "optional": True},
        {"display_name": "Area", "name": "area", "type": "select",
         "options": [{"text": "Client", "value": "client"},
                     {"text": "Server", "value": "server"}]},
        {"display_name": "Urgent", "name": "urgent", "type": "bool", "optional": True,
         "placeholder": "Page the on-call person"},
    ],
}


def api(method, path, body):
    request = urllib.request.Request(
        API + path,
        data=json.dumps(body).encode(),
        method=method,
        headers={"Authorization": "Bearer " + TOKEN, "Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=10) as response:
        return response.status


def open_dialog(trigger):
    return api("POST", "/actions/dialogs/open",
               {"trigger_id": trigger, "url": SELF + "/submit", "dialog": DIALOG})


def ephemeral(user, channel, message):
    api("POST", "/posts/ephemeral",
        {"user_id": user, "post": {"channel_id": channel, "message": message}})


class Handler(BaseHTTPRequestHandler):
    def reply(self, body):
        data = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.path == "/command":
            form = urllib.parse.parse_qs(raw.decode())
            print("command: dialog opened, status", open_dialog(form["trigger_id"][0]))
            self.reply({})
        elif self.path == "/action":
            data = json.loads(raw)
            print("action: dialog opened, status", open_dialog(data["trigger_id"]))
            self.reply({})
        elif self.path == "/menu":
            data = json.loads(raw)
            picked = (data.get("context") or {}).get("selected_option", "")
            print("menu: picked", picked)
            ephemeral(data.get("user_id", ""), data.get("channel_id", ""), "Picked `%s`." % picked)
            self.reply({})
        elif self.path == "/submit":
            data = json.loads(raw)
            user, channel = data.get("user_id", ""), data.get("channel_id", "")
            if data.get("cancelled"):
                print("submit: cancelled, state", data.get("state"))
                ephemeral(user, channel, "Dialog cancelled (state %s)." % data.get("state"))
                self.reply({})
                return
            submission = data.get("submission") or {}
            print("submit:", json.dumps(submission, sort_keys=True))
            if submission.get("name") == "taken":
                self.reply({"errors": {"name": "That name is taken."}})
                return
            ephemeral(user, channel, "Got: `%s`" % json.dumps(submission, sort_keys=True))
            self.reply({})
        else:
            self.send_response(404)
            self.end_headers()

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    print("dialog integration on", SELF)
    ThreadingHTTPServer(("127.0.0.1", 8099), Handler).serve_forever()
