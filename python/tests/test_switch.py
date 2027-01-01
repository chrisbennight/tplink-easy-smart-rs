"""Exercise the bindings against a simulated switch on loopback."""

import itertools
import socket
import struct
import threading
import unittest

import tplink_easy_smart as tp

KEY = b"not the real protocol key"
HOST = "02:00:00:00:00:01"
MAC = "02:00:00:00:00:02"
MACS = bytes.fromhex("020000000002 020000000001")
PASSWORD = "do-not-print"
END = b"\xff\xff\0\0"

INFO = [(1, b"TL-SG108PE\0"), (2, b"closet\0"), (4, bytes([192, 0, 2, 9])),
        (5, bytes([255, 255, 255, 0])), (7, b"1.0.0\0"), (8, b"TL-SG108PE 5.0\0"), (9, b"\1")]
POE_RECOVERY = bytes([1, 192, 0, 2, 30]) + struct.pack(">7HB", 60, 30, 5, 10, 2, 259, 1000, 1)


def crypt(state, data):
    """RC4 from a prepared state. The protected session uses 8 entries."""
    state, i, j, out = list(state), 0, 0, bytearray()
    for byte in data:
        i = (i + 1) % len(state)
        j = (j + state[i]) % len(state)
        state[i], state[j] = state[j], state[i]
        out.append(byte ^ state[(state[i] + state[j]) % len(state)])
    return bytes(out)


def schedule(key):
    state, j = list(range(256)), 0
    for i in range(256):
        j = (j + state[i] + key[i % len(key)]) % 256
        state[i], state[j] = state[j], state[i]
    return state


class FakeSwitch:
    """Answers like a switch. Tables it lacks get no reply unless refused."""

    def __init__(self):
        self.tables = {
            2: INFO,
            12: [(12, b"\1")],
            0x1000: [(0x1000, bytes([1, 1, 0, 1, 6, 0, 1])),
                     (0x1000, bytes([2, 0, 0, 5, 0, 0, 0]))],
            0x3600: [(0x3500, struct.pack(">5H", 640, 10, 640, 91, 549)),
                     (0x3600, bytes([1, 1, 2]) + struct.pack(">5HB", 300, 37, 69, 540, 330, 2)),
                     (0x3600, bytes([2, 0, 0]) + struct.pack(">5HB", 330, 0, 0, 0, 331, 4))],
            0x3800: [(0x3700, b"\0"), (0x3800, POE_RECOVERY)],
            0x3900: [(0x3900, b"\1\0"), (0x3900, b"\2\1")],
            0x4000: [(0x4000, bytes([1, 1, 6]) + struct.pack(">4I", 10, 0, 2**32 - 1, 3))],
        }
        self.refused = {}
        self.ignored = set()
        self.lose_acknowledgement = False
        self.reads = []
        self.writes = []
        self.password = PASSWORD
        self.session = None
        self.static = schedule(KEY)
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.socket.bind(("127.0.0.1", 0))
        self.port = self.socket.getsockname()[1]
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                data, peer = self.socket.recvfrom(65535)
                if (answer := self.answer(data)) is not None:
                    self.socket.sendto(answer, peer)
            except OSError:
                return

    def answer(self, data):
        packet, state = crypt(self.static, data), self.static
        if packet[:2] not in (b"\1\0", b"\1\1", b"\1\3") and self.session is not None:
            if not self.session:
                # The simulator cannot open the offer, so find the state that
                # produces the known start of the first protected read.
                known = b"\1\1" + MACS
                self.session = next(s for s in itertools.permutations(range(8))
                                    if crypt(s, data[:14]) == known)
            packet, state = crypt(self.session, data), self.session
        records, rest = [], packet[32:]
        while rest[:4] != END:
            kind, size = struct.unpack(">HH", rest[:4])
            records.append((kind, rest[4:4 + size]))
            rest = rest[4 + size:]
        status, reply = 0, []
        if packet[1] == 0:
            reply = INFO
        elif packet[1] == 1:
            kind = records[0][0]
            if kind != 0x0901:
                self.reads.append(kind)
                if kind in self.ignored or kind not in self.tables | self.refused:
                    return None
                status, reply = self.refused.get(kind, 0), self.tables.get(kind, [])
        elif records[0][0] == 0x0210:
            self.session, status = (() if records[0][1] else None), 4098
        else:
            status, reply = self.write(dict(records))
            if status is None:
                return None
        head = packet[:1] + bytes([4 if packet[1] == 3 else 2]) + MACS + packet[14:16]
        body = b"".join(struct.pack(">HH", k, len(v)) + v for k, v in reply) + END
        head += struct.pack(">iH", status, 32 + len(body)) + bytes(10)
        return crypt(state, head + body)

    def write(self, records):
        if records.pop(0x0202) != self.password.encode() + b"\0":
            return 1, []
        records.pop(0x0200)
        if not records:
            return 0, []
        self.writes.append(records)
        if self.lose_acknowledgement:
            return None, []
        for kind, value in records.items():
            if kind == 12:
                return 4, []
            if kind == 0x4200:
                return 0, [(kind, value[:1] + b"\2\0\0\0\x1a")]
            for rows in self.tables.values():
                for i, (row, old) in enumerate(rows):
                    if row == kind == 0x1000 and old[0] == value[0]:
                        rows[i] = row, value[:4] + old[4:5] + value[5:6] + old[6:]
                    elif row == kind == 0x3800:
                        rows[i] = row, value[:13] + old[13:19] + value[13:]
                    elif row == kind in (0x3600, 0x3900) and old[0] == value[0]:
                        rows[i] = row, value + old[len(value):]
        return 0, []


class SwitchTest(unittest.TestCase):
    def setUp(self):
        self.fake = FakeSwitch()
        self.addCleanup(self.fake.socket.close)

    def connect(self, **options):
        defaults = dict(interface="127.0.0.1", interface_mac=HOST, static_key=KEY,
                        username="admin", password=PASSWORD, session="static",
                        timeout=0.3, port=self.fake.port, local_port=0)
        return tp.Switch("127.0.0.1", MAC, **defaults | options)

    def test_discovery(self):
        [info] = tp.discover("127.0.0.1", HOST, KEY, "127.0.0.1", window=0.2,
                             port=self.fake.port, local_port=0)
        self.assertEqual((info.mac, info.address, info.hardware, info.gateway),
                         (MAC, "127.0.0.1", "TL-SG108PE 5.0", None))

    def test_full_read(self):
        snapshot = self.connect().read()
        self.assertEqual((snapshot.info.name, snapshot.info.dhcp), ("closet", True))
        first, second = snapshot.ports
        self.assertEqual((first.speed, first.link, first.link_mbps), ("auto", "1000-full", 1000))
        self.assertEqual((second.enabled, second.speed, second.link, second.link_mbps),
                         (False, "100-full", "down", None))
        self.assertEqual(snapshot.counters[0].rx_good, 2**32 - 1)
        self.assertEqual((snapshot.poe_budget.limit_w, snapshot.poe_budget.used_w), (64.0, 9.1))
        first, second = snapshot.poe_ports
        self.assertEqual((first.enabled, first.priority, first.limit_w, first.status,
                          first.power_w, first.current_ma, first.voltage_v, first.device_class),
                         (True, "low", 30.0, "supplying", 3.7, 69, 54.0, 0))
        self.assertEqual((second.limit_w, second.status, second.device_class),
                         ("auto", "short-circuit", None))
        self.assertIs(snapshot.poe_recovery_enabled, False)
        self.assertEqual(snapshot.poe_recovery_ports[0].target, "192.0.2.30")
        self.assertEqual(snapshot.poe_extended, {1: False, 2: True})
        self.assertIs(snapshot.led, True)

    def test_missing_features_are_remembered(self):
        del self.fake.tables[0x3800]
        self.fake.refused[12] = -2
        switch = self.connect()
        for _ in range(2):
            snapshot = switch.read()
            self.assertIsNone(snapshot.poe_recovery_enabled)
            self.assertIsNone(snapshot.poe_recovery_ports)
            self.assertIsNone(snapshot.led)
            self.assertEqual(len(snapshot.poe_ports), 2)
        self.assertEqual((self.fake.reads.count(0x3800), self.fake.reads.count(12)), (2, 1))
        # PoE answered before, so silence is now a failure.
        self.fake.ignored.add(0x3600)
        with self.assertRaises(tp.SwitchTimeoutError):
            switch.read()

    def test_port_change(self):
        self.connect().set_port(2, enabled=True)
        self.assertEqual(self.fake.writes, [{0x1000: bytes([2, 1, 0, 5, 0, 0, 0])}])

    def test_poe_change(self):
        switch = self.connect()
        switch.set_poe_port(1, enabled=False, limit_w=15.4)
        self.assertEqual(self.fake.writes, [{0x3600: bytes([1, 0, 2, 0, 154])}])
        self.assertIs(switch.read().poe_ports[0].enabled, False)
        with self.assertRaises(ValueError):
            switch.set_poe_port(9, enabled=False)

    def test_changes_keep_settings_the_library_does_not_know(self):
        self.fake.tables[0x1000] = [(0x1000, bytes([1, 1, 0, 9, 6, 7, 1]))]
        self.fake.tables[0x3600] = [(0x3600, bytes([1, 1, 8, 2, 88]) + bytes(9))]
        row = bytes([1, 0, 0, 0, 0]) + struct.pack(">7HB", 5, 900, 0, 1, 0, 0, 0, 1)
        self.fake.tables[0x3800] = [(0x3800, row)]
        switch = self.connect()
        switch.set_port(1, enabled=False)
        switch.set_port(1, speed="100-full")
        switch.set_poe_port(1, enabled=False)
        switch.set_poe_recovery_port(1, interval_s=60)
        switch.set_poe_recovery_port(1, target="10.0.1.0")
        switch.set_poe_extended(2, False)
        timing = struct.pack(">4HB", 5, 60, 0, 1, 1)
        self.assertEqual(self.fake.writes, [
            {0x1000: bytes([1, 0, 0, 9, 0, 7, 0])},
            {0x1000: bytes([1, 0, 0, 5, 0, 0, 0])},
            {0x3600: bytes([1, 0, 8, 2, 88])},
            {0x3800: bytes([1, 0, 0, 0, 0]) + timing},
            {0x3800: bytes([1, 10, 0, 1, 0]) + timing},
            {0x3900: b"\2\0"},
        ])

    def test_actions(self):
        switch = self.connect()
        switch.clear_counters()
        switch.restart(save=False)
        result = switch.cable_test(1)
        self.assertEqual((result.condition, result.distance), ("open", 26))
        with self.assertRaises(tp.UnconfirmedError) as raised:
            switch.set_led(False)
        self.assertEqual(raised.exception.status, 4)
        self.assertEqual(self.fake.writes, [{0x4000: b""}, {0x0305: b"\0"},
                                            {0x4200: b"\1\1\0\0\0\0"}, {12: b"\0"}])

    def test_unconfirmed_change_is_sent_once(self):
        self.fake.lose_acknowledgement = True
        with self.assertRaises(tp.UnconfirmedError) as raised:
            self.connect().set_poe_port(1, enabled=False)
        self.assertIsNone(raised.exception.status)
        self.assertEqual(len(self.fake.writes), 1)

    def test_silent_switch_times_out_in_every_session_type(self):
        self.fake.socket.close()
        for options in ({}, {"session": "token", "offer": "fixed-short"}):
            with self.assertRaises(tp.SwitchTimeoutError):
                self.connect(timeout=0.1, **options).set_led(True)

    def test_refused_login_hides_the_password(self):
        self.fake.password = "other"
        switch = self.connect()
        for call in (switch.read, switch.check_login):
            with self.assertRaises(tp.LoginError) as raised:
                call()
            self.assertNotIn(PASSWORD, repr(switch) + repr(raised.exception))

    def test_token_session_is_released_after_each_call(self):
        switch = self.connect(session="token", offer="fixed-short")
        self.assertEqual(len(switch.read().ports), 2)
        self.assertIsNone(self.fake.session)


if __name__ == "__main__":
    unittest.main()
