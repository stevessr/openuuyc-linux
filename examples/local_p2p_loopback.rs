//! Developer-only media loopback. No account/room/signaling service, screen
//! capture, input, or externally reachable listener. SDP is transferred only
//! through this process, between the two explicitly created endpoints.
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use std::{
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::mpsc, time};
use webrtc::{
    api::{
        APIBuilder,
        media_engine::{MIME_TYPE_VP8, MediaEngine},
        setting_engine::SettingEngine,
    },
    ice::{mdns::MulticastDnsMode, network_type::NetworkType},
    ice_transport::ice_candidate_type::RTCIceCandidateType,
    media::Sample,
    peer_connection::{
        RTCPeerConnection, configuration::RTCConfiguration,
        sdp::session_description::RTCSessionDescription,
    },
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::track_local_static_sample::TrackLocalStaticSample,
};

const LIMIT: Duration = Duration::from_secs(15);
// 16x16 blue VP8 keyframe, generated from a synthetic solid color; IVF header omitted.
const FRAME: &[u8] = include_bytes!("fixture/local_p2p_16x16.vp8");

fn check_loopback_sdp(sdp: &str) -> Result<()> {
    let mut candidates = 0;
    for line in sdp.lines() {
        let Some(candidate) = line.strip_prefix("a=candidate:") else {
            continue;
        };
        let fields: Vec<_> = candidate.split_whitespace().collect();
        ensure!(
            fields.len() >= 8
                && fields[1] == "1"
                && fields[2].eq_ignore_ascii_case("udp")
                && fields[4] == "127.0.0.1"
                && fields[5].parse::<u16>().is_ok_and(|port| port != 0)
                && fields[6..8] == ["typ", "host"],
            "unexpected non-loopback candidate in test SDP: component={:?} protocol={:?} address={:?} port={:?} type={:?}",
            fields.get(1),
            fields.get(2),
            fields.get(4),
            fields.get(5),
            fields.get(7),
        );
        candidates += 1;
    }
    ensure!(
        (1..=16).contains(&candidates),
        "gathering produced an invalid loopback candidate count ({candidates})"
    );
    ensure!(
        !sdp.lines().any(|line| line.starts_with("m=application")),
        "media-only fixture must not negotiate a data channel"
    );
    Ok(())
}

// Vendored WebRTC duplicates each host socket into RTP (component 1) and RTCP
// (component 2) SDP lines even with a=rtcp-mux. Verify any component-2 line
// strictly mirrors an authorized component-1 loopback UDP host candidate and
// strip it so emitted SDP matches the probe's component-1-only contract.
fn normalize_local_rtcp_copy(sdp: &str) -> Result<String> {
    ensure!(
        sdp.lines().any(|line| line == "a=rtcp-mux"),
        "expected RTCP mux in generated SDP"
    );
    let candidates: Vec<Vec<&str>> = sdp
        .lines()
        .filter_map(|line| line.strip_prefix("a=candidate:"))
        .map(|line| line.split_whitespace().collect())
        .collect();
    let mut normalized = String::with_capacity(sdp.len());
    for line in sdp.lines() {
        if let Some(candidate) = line.strip_prefix("a=candidate:") {
            let fields: Vec<&str> = candidate.split_whitespace().collect();
            if fields.get(1) == Some(&"2") {
                ensure!(
                    fields.len() >= 8
                        && fields[2].eq_ignore_ascii_case("udp")
                        && fields[4] == "127.0.0.1"
                        && fields[5].parse::<u16>().is_ok_and(|port| port != 0)
                        && fields[6..8] == ["typ", "host"]
                        && candidates.iter().any(|other| {
                            other.len() >= 8
                                && other[1] == "1"
                                && other[0] == fields[0]
                                && other[2].eq_ignore_ascii_case(fields[2])
                                && other[4..8] == fields[4..8]
                        }),
                    "generated RTCP candidate does not mirror the authorized RTP loopback socket"
                );
                continue;
            }
        }
        normalized.push_str(line);
        normalized.push_str("\r\n");
    }
    check_loopback_sdp(&normalized)?;
    Ok(normalized)
}

async fn gather(
    peer: &RTCPeerConnection,
    description: RTCSessionDescription,
) -> Result<RTCSessionDescription> {
    let mut done = peer.gathering_complete_promise().await;
    peer.set_local_description(description).await?;
    done.recv().await;
    let mut description = peer
        .local_description()
        .await
        .context("missing local SDP")?;
    description.sdp = normalize_local_rtcp_copy(&description.sdp)?;
    Ok(description)
}

async fn verify_selected_loopback_pair(peer: &RTCPeerConnection, role: &str) -> Result<()> {
    let pair = peer
        .sctp()
        .transport()
        .ice_transport()
        .get_selected_candidate_pair()
        .await
        .with_context(|| format!("{role} missing selected ICE candidate pair"))?;
    for candidate in [pair.local, pair.remote] {
        ensure!(
            candidate.typ == RTCIceCandidateType::Host && candidate.address == "127.0.0.1",
            "{role} negotiated unexpected selected ICE path",
        );
    }
    Ok(())
}

async fn exercise(host: &RTCPeerConnection, viewer: &RTCPeerConnection) -> Result<()> {
    let (tx, mut rx) = mpsc::channel(1);
    viewer.on_track(Box::new(move |track, _, _| {
        let tx = tx.clone();
        Box::pin(async move {
            let _ = tx.try_send(track);
        })
    }));
    let track = Arc::new(TrackLocalStaticSample::new(
        RTCRtpCodecCapability {
            mime_type: MIME_TYPE_VP8.to_owned(),
            clock_rate: 90_000,
            ..Default::default()
        },
        "synthetic-video".into(),
        "local-p2p".into(),
    ));
    let sender = host.add_track(track.clone()).await?;

    // Manual/non-trickle signaling: these are two trusted in-memory messages,
    // not an example of accepting unauthenticated SDP from a remote party.
    let offer = gather(host, host.create_offer(None).await?).await?;
    check_loopback_sdp(&offer.sdp)?;
    viewer.set_remote_description(offer).await?;
    let answer = gather(viewer, viewer.create_answer(None).await?).await?;
    check_loopback_sdp(&answer.sdp)?;
    host.set_remote_description(answer).await?;

    let mut ticker = time::interval(Duration::from_millis(40));
    let remote = loop {
        tokio::select! {
            _ = ticker.tick() => track.write_sample(&Sample {
                data: Bytes::from_static(FRAME), duration: Duration::from_millis(40),
                ..Default::default()
            }).await?,
            remote = rx.recv() => break remote.context("missing remote video track")?,
        }
    };
    ensure!(
        remote
            .codec()
            .capability
            .mime_type
            .eq_ignore_ascii_case(MIME_TYPE_VP8),
        "the remote track negotiated an unexpected codec"
    );
    let (packet, _) = remote.read_rtp().await?;
    // Tiny frame fits one packet. VP8 uses a one-byte basic descriptor here,
    // or an extended descriptor depending on the negotiated payloader version.
    use webrtc::rtp::{codecs::vp8::Vp8Packet, packetizer::Depacketizer};
    let decoded_payload = Vp8Packet::default().depacketize(&packet.payload)?;
    ensure!(
        decoded_payload.as_ref() == FRAME,
        "received video payload differs"
    );

    verify_selected_loopback_pair(host, "host").await?;
    verify_selected_loopback_pair(viewer, "viewer").await?;
    drop(sender);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut settings = SettingEngine::default();
    settings.set_include_loopback_candidate(true);
    settings.set_ip_filter(Box::new(|ip: IpAddr| ip == IpAddr::V4(Ipv4Addr::LOCALHOST)));
    settings.set_network_types(vec![NetworkType::Udp4]);
    settings.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
    let mut media = MediaEngine::default();
    media.register_default_codecs()?;
    let api = APIBuilder::new()
        .with_setting_engine(settings)
        .with_media_engine(media)
        .build();
    let host = api.new_peer_connection(RTCConfiguration::default()).await?;
    let viewer = api.new_peer_connection(RTCConfiguration::default()).await?;
    let result = time::timeout(LIMIT, exercise(&host, &viewer)).await;
    let closed = time::timeout(Duration::from_secs(3), async {
        tokio::join!(host.close(), viewer.close())
    })
    .await;
    result.context("media loopback timed out")??;
    let (host_close, viewer_close) = closed.context("loopback peer shutdown timed out")?;
    host_close?;
    viewer_close?;
    println!(
        "PASS: VP8 RTP payload delivered over host-only loopback ICE/DTLS-SRTP (no signaling service)"
    );
    Ok(())
}
