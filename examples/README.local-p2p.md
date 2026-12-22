# Independent local P2P media experiment

This developer example runs both endpoints in one process, maintains normal
WebRTC DTLS-SRTP, and exchanges complete offer/answer SDP in memory. Its
candidate IP is strictly 127.0.0.1, with IPv4 UDP and mDNS disabled. It does
not contact a UU service, use STUN/TURN, request screen capture, or negotiate
a data channel. It attempts to transfer one checked-in synthetic VP8
keyframe and compares the received depacketized payload byte-for-byte. This
is not a LAN, cross-device, capture, decode, or remote-control test.

    cargo run --locked --example local_p2p_loopback

The 56-byte frame is the first payload of an IVF generated with
`ffmpeg -f lavfi -i color=c=blue:s=16x16 -frames:v 1 -c:v libvpx -f ivf -`,
stripping the 32-byte IVF file header and first 12-byte frame header.
SHA-256: `c33d2d0ae57620d5fe86e44d53e8bb3922dec76a4713214dea8e0862c196bfed`.

## Path to a cross-device view-only session

1. Add an explicitly selected independent mode on both clients. Pair through
   an authenticated channel the peers choose (e.g. exchange each complete,
   fresh SDP over a trusted channel). The receiver must confirm which sender
   is expected, and the sender must confirm the viewer before capturing.
   Never assume a public or clear-text invite authenticates the peer. Do not
   reuse UU account tokens, rooms, UI approvals, or entitlement snapshots.
2. Explicitly select the local enrolled LAN/overlay address, and allow only
   host candidates matching verified addresses on both ends. Do not expose
   a network signaling listener. Return a clear no-route error when no
   configured path works; do not silently change the official client's path
   or turn on another relay.
3. Adapt the existing platform capture/encoder and receiver separately
   from the UU session. Linux capture selection and consent live under
   `src/platform/linux/capture`; NVENC, VA-API and software encode paths
   live under `src/platform/linux`. The UU host peer bundles capture,
   input, system control and UU authorization; do not instantiate it with
   a synthetic official lease. Test a user-selected source and stop/share
   revocation under Portal before adding more than view-only behavior.
4. Test two real enrolled peers across LAN and the authorized overlay.
   App-level host-to-host ICE is independent from the overlay's direct or
   relayed lower-layer path; report both. Leave multi-peer fan-out,
   renegotiation, audio and remote input out of the first implementation.
