import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch


source = Path(__file__).parents[1] / '.local/bin/gamer-mode'
loader = importlib.machinery.SourceFileLoader('gamer_mode', str(source))
spec = importlib.util.spec_from_loader(loader.name, loader)
mode = importlib.util.module_from_spec(spec)
loader.exec_module(mode)


class GamingModeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.active = {'desktop-browser.service', 'desktop-bar.service', 'desktop-search.service'}
        self.calls = []
        self.fail = None
        self.system_calls = []
        self.system_active = False

    def system_mode(self, action):
        self.system_calls.append(action)
        if action == "status":
            return "Stopped system units: docker.service" if self.system_active else "System gaming mode: off"
        self.system_active = action == "on"

    def ctl(self, action, *args, check=True):
        unit = args[-1]
        self.calls.append((action, unit))
        if (action, unit) == self.fail:
            self.fail = None
            raise subprocess.CalledProcessError(1, action)
        if action == 'is-active':
            return subprocess.CompletedProcess([], int(unit not in self.active), '')
        if action == 'is-enabled':
            return subprocess.CompletedProcess([], 0, 'enabled\n')
        if action == 'stop':
            self.active.discard(unit)
        if action == 'start':
            self.active.add(unit)
        return subprocess.CompletedProcess([], 0, '')

    def run_mode(self, *args, windowless=False):
        with patch.dict(os.environ, XDG_RUNTIME_DIR=self.tmp.name), \
             patch('sys.argv', ['gamer-mode', *args]), \
             patch.object(mode, 'systemctl', self.ctl), \
             patch.object(mode.shutil, 'which', return_value='/system/helper'), \
             patch.object(mode, 'system_mode', side_effect=self.system_mode), \
             patch.object(mode, 'browser_is_windowless', return_value=windowless):
            mode.main()

    def test_preserves_open_browser_and_restores_only_previous_services(self):
        original = self.active.copy()
        self.run_mode('on')
        self.assertEqual(self.active, {'desktop-browser.service'})
        calls = len(self.calls)
        self.run_mode('on')
        self.assertFalse(any(action == 'stop' for action, unit in self.calls[calls:]))
        self.run_mode('off')
        self.assertEqual(self.active, original)
        self.assertEqual([unit for action, unit in self.calls if action == 'start'],
                         ['desktop-search.service', 'desktop-bar.service'])

    def test_explicit_browser_close_and_windowless_browser(self):
        for args, windowless in [(('on', '--close-browser'), False), (('on',), True)]:
            self.run_mode(*args, windowless=windowless)
            self.assertFalse(self.active)
            self.run_mode('off')
            self.assertIn('desktop-browser.service', self.active)

    def test_menu_toggle_keeps_navigation_and_restores_browser(self):
        original = self.active.copy()
        self.run_mode('toggle', '--keep-menu', windowless=True)
        self.assertEqual(self.active, {'desktop-bar.service', 'desktop-search.service'})
        self.run_mode('toggle', '--keep-menu')
        self.assertEqual(self.active, original)

    def test_stop_failure_restores_everything(self):
        original = self.active.copy()
        self.fail = ('stop', 'desktop-search.service')
        with self.assertRaises(subprocess.CalledProcessError):
            self.run_mode('on')
        self.assertEqual(self.active, original)
        self.assertFalse((Path(self.tmp.name) / 'gamer-mode/state.json').exists())

    def test_restore_failure_retains_state_for_retry(self):
        self.run_mode('on')
        self.fail = ('start', 'desktop-bar.service')
        with self.assertRaises(subprocess.CalledProcessError):
            self.run_mode('off')
        state = json.loads((Path(self.tmp.name) / 'gamer-mode/state.json').read_text())
        self.assertEqual(state['units'], ['desktop-bar.service'])
        self.run_mode('off')
        self.assertIn('desktop-bar.service', self.active)

    def test_system_services_follow_mode_and_restore_once(self):
        self.run_mode('on')
        self.run_mode('on')
        self.assertEqual(self.system_calls, ['on', 'on'])
        self.run_mode('off')
        self.assertEqual(self.system_calls, ['on', 'on', 'off'])

    def test_existing_mode_can_add_system_services(self):
        directory = Path(self.tmp.name) / 'gamer-mode'
        directory.mkdir()
        (directory / 'state.json').write_text(json.dumps({'units': []}))
        self.run_mode('on')
        self.assertEqual(self.system_calls, ['on'])
        self.run_mode('off')
        self.assertEqual(self.system_calls, ['on', 'off'])

    def test_helper_uses_real_path_for_sudo_rule_matching(self):
        executable = Path(self.tmp.name) / 'helper'
        executable.touch()
        link = Path(self.tmp.name) / 'link'
        link.symlink_to(executable)
        with patch.object(mode.shutil, 'which', return_value=str(link)), \
             patch.object(mode.subprocess, 'run') as run:
            mode.system_mode('on')
        run.assert_called_once_with(['sudo', '-n', str(executable), 'on'], check=True)

    def test_logout_keeps_system_mode_visible_and_toggle_recovers_it(self):
        self.system_active = True
        with patch("sys.stdout", new_callable=io.StringIO) as output:
            self.run_mode("status")
        self.assertIn("Gaming mode: on", output.getvalue())
        self.assertIn("docker.service", output.getvalue())
        self.run_mode("toggle", "--keep-menu")
        self.assertEqual(self.system_calls, ["status", "status", "off"])
        self.assertFalse(self.system_active)
        self.assertEqual(self.calls, [])

    def test_off_without_a_user_journal_is_idempotent(self):
        self.system_active = True
        self.run_mode("off")
        self.run_mode("off")
        self.assertEqual(self.system_calls, ["off", "off"])
        self.assertFalse(self.system_active)
        self.assertEqual(self.calls, [])


if __name__ == '__main__':
    unittest.main()
