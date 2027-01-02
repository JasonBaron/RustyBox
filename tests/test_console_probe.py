"""Run with Python unittest and pyftpdlib==2.2.0; never connects to a console."""
import importlib.util
import json
import logging
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest

HAS_SERVER = importlib.util.find_spec('pyftpdlib') is not None
SCRIPT = Path(__file__).resolve().parents[1] / 'scripts/probe-console-ftp.py'


@unittest.skipUnless(HAS_SERVER, 'Install pyftpdlib==2.2.0 for isolated FTP probe tests')
class ConsoleProbeTests(unittest.TestCase):
    def setUp(self):
        from pyftpdlib.authorizers import DummyAuthorizer
        from pyftpdlib.handlers import FTPHandler
        from pyftpdlib.servers import FTPServer
        from pyftpdlib.log import config_logging
        config_logging(level=logging.CRITICAL)
        self.temp = tempfile.TemporaryDirectory(prefix='rustybox-probe-test-')
        self.root = Path(self.temp.name)
        (self.root / 'Hdd1').mkdir()
        (self.root / 'Hdd1/existing-game.bin').write_bytes(b'KEEP EXISTING CONTENT')
        credentials = self.root / 'netrc'
        credentials.write_text('machine 127.0.0.1 login probe password temporary-test-password\n')
        credentials.chmod(0o600)
        authorizer = DummyAuthorizer()
        authorizer.add_user('probe', 'temporary-test-password', str(self.root), perm='elradfmwMT')
        class Handler(FTPHandler):
            def ftp_REST(self, line):
                self.respond('502 REST unsupported')
        Handler.authorizer = authorizer
        self.server = FTPServer(('127.0.0.1', 0), Handler)
        self.stop = threading.Event()
        def serve():
            while not self.stop.is_set():
                self.server.serve_forever(timeout=0.02, blocking=False, handle_exit=False)
        self.thread = threading.Thread(target=serve)
        self.thread.start()
        self.report = self.root / 'report.json'
        self.command = [sys.executable, str(SCRIPT), '--host', '127.0.0.1', '--port', str(self.server.socket.getsockname()[1]), '--netrc', str(credentials), '--timeout', '2', '--report', str(self.report)]

    def tearDown(self):
        self.stop.set()
        self.thread.join(timeout=5)
        self.server.close_all()
        self.temp.cleanup()

    def test_complete_probe_rejects_rest_verifies_appe_and_cleans_only_its_sandbox(self):
        result = subprocess.run(self.command + ['--write-tests'], text=True, capture_output=True, timeout=120)
        report = json.loads(self.report.read_text())
        required_failures = [t for t in report['tests'] if t['required'] and t['status'] != 'passed']
        self.assertEqual(result.returncode, 0, required_failures)
        self.assertEqual(required_failures, [])
        tests = {t['name']: t for t in report['tests']}
        self.assertEqual(tests['REST STOR partial-upload resume']['status'], 'unsupported')
        self.assertEqual(tests['REST RETR offset read']['status'], 'unsupported')
        self.assertEqual(tests['APPE partial-upload alternative']['status'], 'passed')
        self.assertEqual(tests['Cleanup owned sandbox']['status'], 'passed')
        self.assertEqual((self.root / 'Hdd1/existing-game.bin').read_bytes(), b'KEEP EXISTING CONTENT')
        self.assertEqual(sorted(p.name for p in (self.root / 'Hdd1').iterdir()), ['existing-game.bin'])
        self.assertNotIn('temporary-test-password', self.report.read_text())

    def test_default_mode_does_not_create_a_sandbox(self):
        result = subprocess.run(self.command, text=True, capture_output=True, timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout)
        report = json.loads(self.report.read_text())
        self.assertFalse(report['write_tests'])
        self.assertIsNone(report['sandbox'])
        self.assertEqual(sorted(p.name for p in (self.root / 'Hdd1').iterdir()), ['existing-game.bin'])

    def test_parent_traversal_is_rejected_before_any_ftp_operation(self):
        result = subprocess.run(self.command + ['--write-tests', '--test-parent', '/Hdd1/../games'], text=True, capture_output=True, timeout=5)
        self.assertEqual(result.returncode, 2)
        self.assertFalse(self.report.exists())


if __name__ == '__main__':
    unittest.main()
