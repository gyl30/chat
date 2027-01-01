from http.server import BaseHTTPRequestHandler, HTTPServer
import threading
import unittest

from chat_bot import Bot, BotError


class BotTest(unittest.TestCase):
    def test_validates_before_connecting(self):
        for url in ("file:///tmp/", "https://me@localhost", "http://localhost/path", "https://localhost#"):
            with self.assertRaises(ValueError):
                Bot(url, "test")
        with self.assertRaises(ValueError):
            Bot("http://localhost", "a\nb")
        bot = Bot("http://127.0.0.1:1", "test")
        for query in (dict(offset=-1), dict(offset=2**63), dict(timeout=31), dict(scope="group")):
            with self.assertRaises(ValueError):
                bot.receive(**query)
        for fields in (dict(key=""), dict(key="x" * 129), dict(key="a\nb"), dict(conversation=True), dict(reply_to=0)):
            with self.assertRaises(ValueError):
                bot.send("测试", **fields)

    def test_does_not_follow_redirect_or_print_response_body(self):
        paths = []

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                paths.append(self.path)
                self.send_response(307)
                self.send_header("Location", "/elsewhere")
                self.end_headers()
                self.wfile.write(self.headers["Authorization"].encode())

        with HTTPServer(("127.0.0.1", 0), Handler) as server:
            worker = threading.Thread(target=server.serve_forever, args=(0.02,))
            worker.start()
            try:
                bot = Bot(f"http://127.0.0.1:{server.server_port}", "TEST_ONLY")
                with self.assertRaises(BotError) as error:
                    bot.me()
                self.assertEqual(error.exception.status, 307)
                self.assertNotIn("TEST_ONLY", str(error.exception))
                self.assertEqual(paths, ["/api/v1/bot/getMe"])
            finally:
                server.shutdown()
                worker.join()
