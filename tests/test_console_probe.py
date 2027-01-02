"""Run with Python unittest and pyftpdlib==2.2.0; never connects to a console."""
import importlib.util
import json
import logging
import os
import ssl
from types import SimpleNamespace
from unittest import mock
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
        self.command = [sys.executable, str(SCRIPT), '--allow-plain-ftp', '--host', '127.0.0.1', '--port', str(self.server.socket.getsockname()[1]), '--netrc', str(credentials), '--timeout', '2', '--report', str(self.report)]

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
        self.assertEqual(tests['SIZE']['status'], 'passed')
        self.assertEqual(tests['SIZE']['detail'], report['payload_bytes'])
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


    def test_secure_default_refuses_plain_listener_before_login(self):
        cmd = [arg for arg in self.command if arg != '--allow-plain-ftp']
        result = subprocess.run(cmd, text=True, capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 1)
        report = json.loads(self.report.read_text())
        self.assertEqual(report['transport'], 'ftps')
        self.assertEqual(report['summary']['required_failed'], 1)
        self.assertEqual(len(report['tests']), 1)
        self.assertNotIn('temporary-test-password', result.stdout + self.report.read_text())

    def test_explicit_report_is_private_and_ignores_old_temporary_name(self):
        old = self.root / 'report.json.tmp'
        old.symlink_to(self.root / 'netrc')
        credentials = (self.root / 'netrc').read_bytes()
        self.report.write_text('old report')
        self.report.chmod(0o644)
        result = subprocess.run(self.command, text=True, capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(json.loads(self.report.read_text())['transport'], 'ftp')
        self.assertEqual(self.report.stat().st_mode & 0o777, 0o600)
        self.assertEqual((self.root / 'netrc').read_bytes(), credentials)
        self.assertTrue(old.is_symlink())

    def test_refuse_report_links_and_credentials_before_contact(self):
        target = self.root / 'other'
        target.write_text('keep')
        self.report.symlink_to(target)
        for path in (self.report, self.root / 'netrc'):
            result = subprocess.run(self.command[:-1] + [str(path)], text=True,
                                    capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 2)
            self.assertIn('regular report path', result.stderr)
        self.assertEqual(target.read_text(), 'keep')
        self.assertTrue(self.report.is_symlink())

    def test_private_default_reports_do_not_collide(self):
        for _ in range(2):
            result = subprocess.run(self.command[:-2], text=True, capture_output=True,
                                    env=dict(os.environ, HOME=str(self.root)), timeout=10)
            self.assertEqual(result.returncode, 0, result.stdout)
        folder = self.root / '.rustybox' / 'reports'
        self.assertEqual(folder.stat().st_mode & 0o777, 0o700)
        self.assertEqual(len(list(folder.glob('ftp-*.json'))), 2)


class ProbeUnitTests(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location('probe', SCRIPT)
        self.module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.module)
        args = SimpleNamespace(host='localhost', port=21, timeout=2, test_parent='/Hdd1',
                               allow_plain_ftp=False, payload_mib=1, write_tests=False)
        self.probe = self.module.Probe(args, ('user', '', 'test-only'))

    def test_verified_tls_before_data_commands(self):
        with mock.patch.object(self.module.ftplib, 'FTP_TLS') as factory:
            with self.probe.session() as client:
                ctx = factory.call_args.kwargs['context']
                self.assertTrue(ctx.check_hostname)
                self.assertEqual(ctx.verify_mode, ssl.CERT_REQUIRED)
                self.assertEqual(client.method_calls, [
                    mock.call.connect('localhost', 21),
                    mock.call.login('user', 'test-only', '', secure=True),
                    mock.call.prot_p(),
                ])
            client.close.assert_called_once()

    def test_failed_checkpoint_preserves_prior_report(self):
        with tempfile.TemporaryDirectory() as directory:
            report = Path(directory) / 'report.json'
            self.probe.args.report = report
            report.write_text('last checkpoint')
            self.probe.report['invalid'] = object()
            with self.assertRaises(TypeError):
                self.probe.save()
            self.assertEqual(report.read_text(), 'last checkpoint')
            self.assertEqual(list(Path(directory).iterdir()), [report])

    def test_rejects_incorrect_remote_size(self):
        self.probe.created = True
        with mock.patch.object(self.probe, 'session') as session:
            session.return_value.__enter__.return_value.size.return_value = 1
            with self.assertRaisesRegex(AssertionError, 'got 1'):
                self.probe.payload_size()

    def test_readback_catches_same_length_changes(self):
        with mock.patch.object(self.probe, 'read', return_value=b'bad'):
            with self.assertRaisesRegex(AssertionError, 'SHA256'):
                self.probe.verify('payload.bin', b'abc')

    def test_checksum_requires_full_token(self):
        self.probe.created = True
        with mock.patch.object(self.probe, 'command', return_value='211 CRC ABCD1234'):
            self.assertTrue(self.probe.checksum('XCRC', 'abcd1234')['matches'])
        with mock.patch.object(self.probe, 'command', return_value='211 CRC ABCD12340'):
            with self.assertRaises(AssertionError):
                self.probe.checksum('XCRC', 'ABCD1234')


if __name__ == '__main__':
    unittest.main()
