import copy
from dataclasses import replace
import unittest
from unittest.mock import patch

from overlay_pairing_probe import (
    ApprovedPairing, Reject, discover_adapters, json_body, probe_selected, select_endpoint,
    verify_remote_candidates, verify_route,
)


def iplink():
    return [{"ifindex": 9, "ifname": "odd-tun", "flags": ["UP"],
             "addr_info": [{"local": "100.90.0.2"}]}]


class PairingTests(unittest.TestCase):
    def setUp(self):
        self.pair = ApprovedPairing("UU-ref", "tailscale", "nlocal", "100.90.0.2",
                                   "nremote", "100.90.0.3")
        self.ts = {"BackendState": "Running",
                   "Self": {"ID": "nlocal", "TailscaleIPs": ["100.90.0.2"]},
                   "Peer": {"key-can-change": {"ID": "nremote", "HostName": "not-an-identifier",
                                               "Online": True, "TailscaleIPs": ["100.90.0.3"]}}}
        self.easy = [
            {"id": "2187", "ipv4": "100.90.0.2", "cost": "Local"},
            {"id": "2188", "ipv4": "100.90.0.3", "cost": "relay(2)"},
        ]

    def test_tailscale_uses_stable_id_not_key_or_hostname(self):
        self.ts["Peer"]["rotated"] = self.ts["Peer"].pop("key-can-change")
        endpoint = select_endpoint(self.pair, "UU-ref", self.ts, iplink())
        self.assertEqual((endpoint.interface, endpoint.interface_index), ("odd-tun", 9))

    def test_discovery_uses_self_rows_and_rejects_provider_collision(self):
        self.assertEqual(discover_adapters({"tailscale": self.ts}, iplink()),
                         [("tailscale", 9, "odd-tun")])
        self.assertEqual(discover_adapters({"tailscale": self.ts, "easytier": self.easy}, iplink()), [])
        self.assertEqual(discover_adapters({"tailscale": self.ts}, iplink() * 2), [])
        self.assertEqual(discover_adapters({"tailscale": self.ts}, []), [])

    def test_different_uu_device_never_resolved_from_hostname(self):
        self.ts["Peer"]["key-can-change"]["HostName"] = "different-uu-device"
        with self.assertRaises(Reject):
            select_endpoint(self.pair, "different-uu-device", self.ts, iplink())

    def test_offline_or_inactive_ts_is_refused(self):
        for mutate in (
            lambda s: s.update(BackendState="NeedsLogin"),
            lambda s: s["Peer"]["key-can-change"].update(Online=False),
        ):
            with self.subTest(mutate=mutate):
                candidate = copy.deepcopy(self.ts)
                mutate(candidate)
                with self.assertRaises(Reject):
                    select_endpoint(self.pair, "UU-ref", candidate, iplink())

    def test_identity_ip_stale_or_duplicate_refused(self):
        for mutate in (
            lambda s: s["Self"].update(ID="new-local-id"),
            lambda s: s["Peer"]["key-can-change"].update(ID="wrong"),
            lambda s: s["Peer"]["key-can-change"].update(TailscaleIPs=["100.90.0.4"]),
            lambda s: s["Peer"].update(duplicate={"ID": "new", "TailscaleIPs": ["100.90.0.3"]}),
            lambda s: s["Peer"].update(duplicate={"ID": "nremote", "TailscaleIPs": ["100.90.0.4"]}),
        ):
            with self.subTest(mutate=mutate):
                candidate = copy.deepcopy(self.ts)
                mutate(candidate)
                with self.assertRaises(Reject):
                    select_endpoint(self.pair, "UU-ref", candidate, iplink())

    def test_missing_down_duplicate_or_tentative_interface_refused(self):
        for links in (
            [], iplink() * 2, [{**iplink()[0], "flags": []}],
            [{**iplink()[0], "addr_info": [{"local": "100.90.0.2", "flags": ["tentative"]}]}],
            [{**iplink()[0], "addr_info": [{"local": "100.90.0.2", "deprecated": True}]}],
        ):
            with self.subTest(links=links):
                with self.assertRaises(Reject):
                    select_endpoint(self.pair, "UU-ref", self.ts, links)

    def test_no_ip_range_or_interface_name_heuristic(self):
        p = replace(self.pair, local_ip="10.30.0.2", remote_ip="10.30.0.3")
        self.ts["Self"]["TailscaleIPs"] = [p.local_ip]
        self.ts["Peer"]["key-can-change"]["TailscaleIPs"] = [p.remote_ip]
        links = [{**iplink()[0], "addr_info": [{"local": p.local_ip}]}]
        self.assertEqual(select_endpoint(p, "UU-ref", self.ts, links).interface_index, 9)

    def test_easytier_scope_and_observed_peer_id_pinned(self):
        p = replace(self.pair, provider="easytier", local_id="2187", remote_id="2188")
        self.assertEqual(select_endpoint(p, "UU-ref", self.easy, iplink()).provider, "easytier")
        self.assertEqual(select_endpoint(p, "UU-ref", [{"result": self.easy}], iplink()).provider, "easytier")
        for snapshot in (
            [{"result": self.easy}, {"result": self.easy}],
            [self.easy[0], {**self.easy[1], "id": "2189"}],
            [self.easy[0], {**self.easy[1], "cost": "Unknown"}],
            [self.easy[0], {**self.easy[1], "ipv4": "100.90.0.4"}],
        ):
            with self.subTest(snapshot=snapshot):
                with self.assertRaises(Reject):
                    select_endpoint(p, "UU-ref", snapshot, iplink())

    def test_route_strict_matching(self):
        endpoint = select_endpoint(self.pair, "UU-ref", self.ts, iplink())
        route = {"dst": endpoint.remote_ip, "dev": endpoint.interface, "from": endpoint.local_ip}
        self.assertIs(verify_route(endpoint, [route]), endpoint)
        for change in ({"dev": "eth0"}, {"from": "100.90.0.8"}, {"type": "blackhole"},
                       {"dst": "100.90.0.8"}):
            with self.subTest(change=change):
                with self.assertRaises(Reject):
                    verify_route(endpoint, [{**route, **change}])

    def test_only_one_explicit_route_queried_no_packet_probe(self):
        route = [{"dst": self.pair.remote_ip, "dev": "odd-tun", "from": self.pair.local_ip}]
        with patch("overlay_pairing_probe.read_command", side_effect=[self.ts, iplink(), route]) as run:
            endpoint = probe_selected(self.pair, "UU-ref")
        self.assertEqual(endpoint.interface, "odd-tun")
        self.assertEqual([c.args[0] for c in run.call_args_list], [
            ("tailscale", "status", "--json"),
            ("ip", "-j", "address", "show", "up"),
            ("ip", "-j", "-4", "route", "get", "100.90.0.3", "from", "100.90.0.2"),
        ])

    def test_sdp_candidate_only_exact_peer_no_turn_or_datachannel(self):
        endpoint = select_endpoint(self.pair, "UU-ref", self.ts, iplink())
        sdp = "v=0\r\nm=video 54321 UDP/TLS/RTP/SAVPF 96\r\n"
        candidate = "a=candidate:1 1 udp 2130706431 100.90.0.3 54321 typ host\r\n"
        verify_remote_candidates(endpoint, sdp + candidate)
        for edit in (
            sdp, sdp + candidate.replace("100.90.0.3", "100.90.0.4"),
            sdp + candidate.replace("1 1 udp", "1 2 udp"),
            sdp + candidate.replace("typ host", "typ relay"),
            sdp + candidate.replace("54321", "65536"),
            sdp + candidate + "\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n",
            sdp + candidate + candidate.replace("100.90.0.3", "100.90.0.4"),
        ):
            with self.subTest(edit=edit):
                with self.assertRaises(Reject):
                    verify_remote_candidates(endpoint, edit)

    def test_reports_lower_layer_overlay_path(self):
        p = replace(self.pair, provider="easytier", local_id="2187", remote_id="2188")
        self.assertEqual(select_endpoint(p, "UU-ref", self.easy, iplink()).overlay_path, "relay(2)")
        direct_easy = [self.easy[0], {**self.easy[1], "cost": "p2p"}]
        self.assertEqual(select_endpoint(p, "UU-ref", direct_easy, iplink()).overlay_path, "p2p")

        self.assertEqual(select_endpoint(self.pair, "UU-ref", self.ts, iplink()).overlay_path, "unknown")
        ts_relay = copy.deepcopy(self.ts)
        ts_relay["Peer"]["key-can-change"]["Relay"] = "hkg"
        self.assertEqual(select_endpoint(self.pair, "UU-ref", ts_relay, iplink()).overlay_path, "relay")
        ts_direct = copy.deepcopy(ts_relay)
        ts_direct["Peer"]["key-can-change"]["CurAddr"] = "203.0.113.5:41641"
        self.assertEqual(select_endpoint(self.pair, "UU-ref", ts_direct, iplink()).overlay_path, "direct")

    def test_ipv6_canonical_matching_and_easytier_ipv4_only(self):
        p6 = replace(self.pair, local_ip="FD7A:115C:A1E0::0002", remote_ip="FD7A:115C:A1E0::0003")
        ts6 = copy.deepcopy(self.ts)
        ts6["Self"]["TailscaleIPs"] = ["fd7a:115c:a1e0::2"]
        ts6["Peer"]["key-can-change"]["TailscaleIPs"] = ["fd7a:115c:a1e0::3"]
        links6 = [{**iplink()[0], "addr_info": [{"local": "fd7a:115c:a1e0::2"}]}]
        endpoint = select_endpoint(p6, "UU-ref", ts6, links6)
        self.assertEqual((endpoint.local_ip, endpoint.remote_ip), ("fd7a:115c:a1e0::2", "fd7a:115c:a1e0::3"))
        verify_route(endpoint, [{"dst": "FD7A:115C:A1E0::0003", "dev": "odd-tun", "from": "FD7A:115C:A1E0::0002"}])
        sdp6 = (
            "v=0\r\nm=video 54321 UDP/TLS/RTP/SAVPF 96\r\n"
            "a=candidate:1 1 udp 2130706431 FD7A:115C:A1E0::0003 54321 typ host\r\n"
        )
        verify_remote_candidates(endpoint, sdp6)
        with self.assertRaisesRegex(Reject, "IPv4"):
            select_endpoint(replace(p6, provider="easytier", local_id="2187", remote_id="2188"), "UU-ref", self.easy, links6)

    def test_duplicate_json_key_invalid(self):
        with self.assertRaises(Reject):
            json_body(b'{"device_id":"1","device_id":"2"}')


if __name__ == "__main__":
    unittest.main()
