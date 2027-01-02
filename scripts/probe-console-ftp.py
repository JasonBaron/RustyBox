#!/usr/bin/env python3
"""Comprehensive Aurora FTP diagnostics. Write tests use only a unique sandbox.
Credentials are loaded from .netrc and are never included in the report.
No reboot, restart, shutdown, launch, scan or plugin-control commands are run.
"""
import argparse
import contextlib
import datetime
import ftplib
import hashlib
import io
import json
import netrc
from pathlib import Path
import posixpath
import re
import secrets
import ssl
import tempfile
import time
import uuid
import zlib


class Probe:
    def __init__(self, args, auth):
        self.args, self.auth = args, auth
        self.root = args.test_parent.rstrip('/') + '/RustyBoxProbe-' + uuid.uuid4().hex[:16]
        self.created = False
        self.files, self.dirs = set(), set()
        self.payload = secrets.token_bytes(args.payload_mib * 1048576)
        self.report = {
            'schema': 1, 'transport': 'ftp' if args.allow_plain_ftp else 'ftps', 'host': args.host, 'port': args.port,
            'started': datetime.datetime.now(datetime.timezone.utc).isoformat(),
            'write_tests': args.write_tests, 'sandbox': self.root if args.write_tests else None,
            'payload_bytes': len(self.payload), 'tests': [],
            'not_executed': ['REBOOT', 'RESTART', 'SHUTDOWN', 'LAUNCH', 'INITIATESCAN', 'NOVA plugin control', 'formatting', 'writes to existing game files'],
        }

    @contextlib.contextmanager
    def session(self):
        # Explicit FTPS protects both control and data. Never retry a TLS failure in clear text.
        context = ssl.create_default_context(ssl.Purpose.SERVER_AUTH)
        context.verify_mode = ssl.CERT_REQUIRED
        context.check_hostname = True
        ftp = ftplib.FTP_TLS(context=context, timeout=self.args.timeout)
        try:
            ftp.connect(self.args.host, self.args.port)
            user, account, password = self.auth
            secure = not self.args.allow_plain_ftp
            ftp.login(user, password, account or '', secure=secure)
            if secure:
                ftp.prot_p()
            yield ftp
        finally:
            ftp.close()  # Never reuse a channel after an unsupported/data-transfer probe.

    def save(self):
        path = self.args.report
        if path.is_symlink():
            raise ValueError('Refusing to write a report through a symlink')
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        # Exclusive creation, mode 0600, same filesystem for atomic replacement.
        stream = tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=path.parent,
                                             delete=False)
        temp = Path(stream.name)
        try:
            with stream:
                json.dump(self.report, stream, indent=2)
                stream.write('\n')
            temp.replace(path)
        finally:
            temp.unlink(missing_ok=True)

    def run(self, name, callback, required=False):
        started = time.monotonic()
        try:
            detail = callback()
            result = {'status': 'passed', 'detail': detail}
        except Exception as exc:
            message = str(exc)
            for secret in (self.auth[0], self.auth[2]):
                if secret:
                    message = message.replace(secret, '<redacted>')
            unsupported = isinstance(exc, ftplib.error_perm) and message[:3] in ('500', '501', '502', '504')
            result = {'status': 'unsupported' if unsupported else 'failed', 'error': type(exc).__name__, 'detail': message}
        result.update(name=name, required=required, elapsed_seconds=round(time.monotonic() - started, 3))
        self.report['tests'].append(result)
        print(f"[{result['status'].upper()}] {name}: {result['detail']}", flush=True)
        self.save()
        return result['status'] == 'passed'

    def command(self, command, cwd=None):
        with self.session() as ftp:
            if cwd:
                ftp.cwd(cwd)
            return ftp.sendcmd(command)

    def path(self, name):
        if not self.created or name.startswith('/') or any(p in ('', '.', '..') for p in name.split('/')) or any(c in name for c in '\\\r\n'):
            raise ValueError('Refusing a path outside the owned test sandbox')
        return self.root + '/' + name

    def mkdir(self, name):
        with self.session() as ftp:
            current = ''
            for part in name.split('/'):
                current = current + '/' + part if current else part
                path = self.path(current)
                if path not in self.dirs:
                    ftp.mkd(path)
                    self.dirs.add(path)
        return name

    def store(self, name, data, command='STOR', rest=None, passive=True):
        path = self.path(name)
        self.files.add(path)  # Include half-written files in cleanup.
        with self.session() as ftp:
            ftp.set_pasv(passive)
            response = ftp.storbinary(command + ' ' + path, io.BytesIO(data), rest=rest)
        return response

    def read(self, name, rest=None):
        data = bytearray()
        def receive(block):
            if len(data) + len(block) > len(self.payload) * 2 + 1048576:
                raise RuntimeError('Read exceeded the diagnostic payload limit')
            data.extend(block)
        with self.session() as ftp:
            ftp.retrbinary('RETR ' + self.path(name), receive, rest=rest)
        return bytes(data)

    def verify(self, name, expected):
        actual = self.read(name)
        if actual != expected:
            raise AssertionError(f'{name}: expected {len(expected)} bytes SHA256 {hashlib.sha256(expected).hexdigest()}, got {len(actual)} bytes SHA256 {hashlib.sha256(actual).hexdigest()}')
        return {'bytes': len(actual), 'sha256': hashlib.sha256(actual).hexdigest()}

    def listing(self, folder='', argument=None):
        with self.session() as ftp:
            ftp.cwd(self.root if not folder else self.path(folder))
            lines = []
            ftp.retrlines('LIST' + ((' ' + argument) if argument else ''), lines.append)
            return lines[:256]

    def setup(self):
        with self.session() as ftp:
            ftp.mkd(self.root)  # Success is required; never adopt an existing directory.
        self.created = True
        return self.root

    def payload_size(self):
        with self.session() as ftp:
            ftp.voidcmd('TYPE I')
            size = ftp.size(self.path('payload.bin'))
        if size != len(self.payload):
            raise AssertionError(f'Expected {len(self.payload)} bytes, got {size}')
        return size

    def checksum(self, command, expected):
        response = self.command(command + ' ' + self.path('payload.bin'))
        width = len(expected)
        values = re.findall(r'(?<![0-9A-Za-z])([0-9A-Fa-f]{' + str(width) + r'})(?![0-9A-Za-z])', response)
        matches = [value for value in values if value.lower() == expected.lower()]
        if not matches:
            raise AssertionError(f'No matching {width}-digit checksum; expected {expected}; server response: {response}')
        return {'response': response, 'expected': expected, 'matches': True}

    def rename_file(self):
        self.files.add(self.path('renamed.bin'))
        with self.session() as ftp:
            ftp.rename(self.path('payload.bin'), self.path('renamed.bin'))
        result = self.verify('renamed.bin', self.payload)
        with self.session() as ftp:
            ftp.rename(self.path('renamed.bin'), self.path('payload.bin'))
        return result

    def overwrite(self):
        self.store('overwrite.bin', self.payload)
        self.store('overwrite.bin', b'shorter replacement')
        return self.verify('overwrite.bin', b'shorter replacement')

    def resume(self, append=False):
        name = 'append.bin' if append else 'resume.bin'
        offset = len(self.payload) // 2
        self.store(name, self.payload[:offset])
        self.store(name, self.payload[offset:], command='APPE' if append else 'STOR', rest=None if append else offset)
        return self.verify(name, self.payload)

    def interrupted(self):
        name = 'interrupted.bin'
        self.files.add(self.path(name))
        with self.session() as ftp:
            ftp.voidcmd('TYPE I')
            data = ftp.transfercmd('STOR ' + self.path(name))
            try:
                data.sendall(self.payload[:len(self.payload) // 3])
            finally:
                data.close()
            # Drop the control channel without consuming completion replies.
        self.store(name, self.payload)
        return self.verify(name, self.payload)

    def early_read(self):
        result = {}
        with self.session() as ftp:
            ftp.voidcmd('TYPE I')
            data = ftp.transfercmd('RETR ' + self.path('payload.bin'))
            result['prefix_bytes'] = len(data.recv(4096))
            data.close()
            try:
                result['completion'] = ftp.voidresp()
            except ftplib.all_errors as exc:
                result['completion_error'] = str(exc)
            try:
                reply = ftp.sendcmd('NOOP')
                result['noop_reply'] = reply
                result['same_session_synchronized'] = reply.startswith('200')
            except ftplib.all_errors as exc:
                result['noop_error'] = str(exc)
                result['same_session_synchronized'] = False
        result['fresh_session_noop'] = self.command('NOOP')
        return result

    def file_names(self):
        results = {}
        for name in ["spaces & apostrophe's (1).bin", 'plus+name.bin', 'comma,name.bin', 'semi;name.bin', 'equal=name.bin', 'brackets[name].bin', 'unicode-é.bin', 'n42_' + 'x' * 38, 'n43_' + 'x' * 39]:
            def test(name=name):
                self.store(name, b'filename test')
                return self.verify(name, b'filename test')
            results[name] = self.run('Filename ' + repr(name), test)
        return results

    def directory_rename(self):
        self.mkdir('rename-from')
        target = self.path('rename-to')
        self.dirs.add(target)
        with self.session() as ftp:
            ftp.rename(self.path('rename-from'), target)
            ftp.cwd(target)
            return ftp.pwd()

    def delete_tests(self):
        self.store('delete-me.bin', b'delete test')
        with self.session() as ftp:
            ftp.delete(self.path('delete-me.bin'))
        with self.session() as ftp:
            ftp.cwd(self.root)
            lines = []
            ftp.retrlines('LIST', lines.append)
            if any(line.endswith(' delete-me.bin') for line in lines):
                raise AssertionError('Deleted test file is still listed')
        self.mkdir('remove-me')
        with self.session() as ftp:
            ftp.rmd(self.path('remove-me'))
        return 'DELE removed its test file; RMD removed its empty test directory'

    def layouts(self):
        expected = []
        for i in range(4):
            for base in [f'title-layout/{0x12340000 + i:08X}/00007000', f'name-layout/Game {i}/{0x12340000 + i:08X}/00007000']:
                self.mkdir(base)
                name = base + '/header.bin'
                data = f'layout test {i}'.encode()
                self.store(name, data)
                self.verify(name, data)
                expected.append(self.path(name))
        return {'verified_paths': expected, 'note': 'Tests FTP directory behavior; does not exercise RustyBox UI planning or conversion.'}

    def cleanup(self):
        if not self.created:
            return {'removed': True, 'note': 'No sandbox was created'}
        errors = []
        # Only exact paths tracked under the newly created sandbox are eligible.
        for path in sorted(self.files):
            try:
                with self.session() as ftp:
                    ftp.delete(path)
            except ftplib.error_perm as exc:
                if not str(exc).startswith('550'):
                    errors.append(f'{path}: {exc}')
            except Exception as exc:
                errors.append(f'{path}: {type(exc).__name__}: {exc}')
        for path in sorted(self.dirs, key=lambda p: p.count('/'), reverse=True):
            try:
                with self.session() as ftp:
                    ftp.rmd(path)
            except ftplib.error_perm as exc:
                if not str(exc).startswith('550'):
                    errors.append(f'{path}: {exc}')
            except Exception as exc:
                errors.append(f'{path}: {type(exc).__name__}: {exc}')
        try:
            with self.session() as ftp:
                ftp.rmd(self.root)
        except Exception as exc:
            errors.append(f'{self.root}: {type(exc).__name__}: {exc}')
        if errors:
            raise RuntimeError('Cleanup incomplete. Review only this sandbox: ' + '; '.join(errors))
        return {'removed': True, 'sandbox': self.root}

    def execute(self):
        try:
            def connect():
                with self.session() as ftp:
                    return ftp.getwelcome()
            if not self.run('Connect and authenticate', connect, required=True):
                return
            for command in ['SYST', 'FEAT', 'HELP', 'HELP SITE', 'NOOP', 'PWD', 'TYPE I', 'OPTS UTF8 ON', 'SITE REVISION', 'SITE STORAGEINFO', 'SITE MEMORYINFO', 'REST 0']:
                self.run(command, lambda command=command: self.command(command))
            drive = '/' + self.args.test_parent.strip('/').split('/')[0]
            self.run('Free bytes after CWD ' + drive, lambda: self.command('SITE DRIVEBYTESFREE', drive))
            if not self.args.write_tests:
                return
            if not self.run('Create owned sandbox (MKD)', self.setup, required=True):
                return
            self.run('Nested directory creation', lambda: self.mkdir('nested/deep'), required=True)
            self.run('STOR binary upload', lambda: self.store('payload.bin', self.payload), required=True)
            self.run('RETR exact binary readback', lambda: self.verify('payload.bin', self.payload), required=True)
            self.run('LIST after CWD', self.listing, required=True)
            self.run('XCRC absolute path', lambda: self.checksum('XCRC', f'{zlib.crc32(self.payload):08X}'))
            # Compare the legacy FTP response only. Required verification compares every byte.
            self.run('SITE MD5HASH absolute path', lambda: self.checksum('SITE MD5HASH', hashlib.md5(self.payload, usedforsecurity=False).hexdigest()))
            self.run('SIZE', self.payload_size)
            self.run('MDTM', lambda: self.command('MDTM ' + self.path('payload.bin')))
            self.run('STAT file', lambda: self.command('STAT ' + self.path('payload.bin')))
            def nlst():
                with self.session() as ftp:
                    ftp.cwd(self.root)
                    return ftp.nlst()
            def mlsd():
                with self.session() as ftp:
                    return list(ftp.mlsd(self.root))
            self.run('NLST', nlst)
            self.run('MLSD', mlsd)
            self.run('RNFR/RNTO file and restore', self.rename_file, required=True)
            self.run('RNFR/RNTO directory', self.directory_rename, required=True)
            self.run('STOR overwrites and truncates', self.overwrite, required=True)
            self.run('Case-insensitive file lookup', lambda: self.verify('PAYLOAD.BIN', self.payload))
            self.run('REST RETR offset read', lambda: self._verify_resume_read())
            self.run('REST STOR partial-upload resume', self.resume)
            self.run('APPE partial-upload alternative', lambda: self.resume(append=True))
            self.run('Dropped upload, reconnect, restart from zero', self.interrupted, required=True)
            self.run('Early RETR close and same-session synchronization', self.early_read)
            def epsv():
                with self.session() as ftp:
                    return ftp.sendcmd('EPSV')
            self.run('EPSV negotiation', epsv)
            def active():
                self.store('active.bin', b'active mode test', passive=False)
                return self.verify('active.bin', b'active mode test')
            self.run('Active-mode upload and readback', active)
            self.run('Filename boundary tests', self.file_names)
            self.run('Prepare LIST marker', lambda: self.store('nested/marker.bin', b'listing marker'), required=True)
            def list_argument():
                root, argument, nested = self.listing(), self.listing(argument=self.path('nested')), self.listing('nested')
                return {'argument_honored': argument == nested and argument != root, 'argument_ignored': argument == root and argument != nested, 'cwd_listing': root, 'argument_listing': argument, 'nested_listing': nested}
            self.run('LIST argument behavior', list_argument)
            self.run('Both layouts and small batch directory writes', self.layouts, required=True)
            self.run('DELE and RMD', self.delete_tests, required=True)
        finally:
            if self.created:
                self.run('Cleanup owned sandbox', self.cleanup, required=True)
                drive = '/' + self.args.test_parent.strip('/').split('/')[0]
                self.run('Free bytes after cleanup', lambda: self.command('SITE DRIVEBYTESFREE', drive))
            self.report['summary'] = {status: sum(t['status'] == status for t in self.report['tests']) for status in ('passed', 'failed', 'unsupported')}
            self.report['summary']['required_failed'] = sum(t['required'] and t['status'] != 'passed' for t in self.report['tests'])
            print('\nSummary: ' + json.dumps(self.report['summary']), flush=True)
            self.report['finished'] = datetime.datetime.now(datetime.timezone.utc).isoformat()
            self.save()
            print('\nJSON report: ' + str(self.args.report.absolute()), flush=True)

    def _verify_resume_read(self):
        offset = len(self.payload) // 2
        data = self.read('payload.bin', rest=offset)
        if data != self.payload[offset:]:
            raise AssertionError('REST RETR returned the wrong bytes')
        return {'offset': offset, 'bytes': len(data)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--host', required=True)
    parser.add_argument('--port', type=int, default=21)
    parser.add_argument('--netrc')
    parser.add_argument('--timeout', type=float, default=10)
    parser.add_argument('--payload-mib', type=int, choices=range(1, 17), default=1)
    parser.add_argument('--test-parent', default='/Hdd1')
    parser.add_argument('--write-tests', action='store_true', help='Enable writes and deletes exclusively inside a new unique test directory')
    parser.add_argument('--allow-plain-ftp', action='store_true',
                        help='Use unencrypted FTP for Aurora on a trusted LAN only')
    parser.add_argument('--report', type=Path)
    args = parser.parse_args()
    if not 1 <= args.timeout <= 120:
        parser.error('--timeout must be between 1 and 120 seconds')
    if not args.test_parent.startswith('/') or '\\' in args.test_parent or any(part in ('.', '..') for part in args.test_parent.split('/')) or any(ord(c) < 32 for c in args.test_parent):
        parser.error('--test-parent must be an absolute console directory without traversal or control characters')
    args.test_parent = posixpath.normpath(args.test_parent)
    credentials = Path(args.netrc).expanduser() if args.netrc else Path.home() / '.netrc'
    args.report = (args.report or Path.home() / '.rustybox' / 'reports'
                   / f'ftp-{uuid.uuid4().hex}.json').expanduser()
    if args.report.is_symlink() or args.report.resolve() == credentials.resolve():
        parser.error('Choose a regular report path separate from the credentials file')
    auth = netrc.netrc(str(credentials) if args.netrc else None).authenticators(args.host)
    if not auth:
        parser.error(f'No .netrc entry for {args.host}')
    if args.allow_plain_ftp:
        print('Warning: FTP sends credentials and data in clear text. Use a trusted LAN only.')
    probe = Probe(args, auth)
    probe.save()  # Validate report access before contacting the console.
    probe.execute()
    raise SystemExit(1 if any(t['required'] and t['status'] != 'passed' for t in probe.report['tests']) else 0)


if __name__ == '__main__':
    main()
