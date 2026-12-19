//! CI-only VP8 transport check in two disjoint EasyTier test containers.
//! SDP is passed via a trusted local mount, not via an application signaling service.
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use std::{
    net::{IpAddr, Ipv4Addr},
    fs, path::Path,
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

fn check_overlay_sdp(sdp: &str, expected: Ipv4Addr) -> Result<()> {
    let mut candidates = 0;
    for line in sdp.lines() {
        let Some(candidate) = line.strip_prefix("a=candidate:") else {
            continue;
        };
        let fields: Vec<_> = candidate.split_whitespace().collect();
        ensure!(
            fields.len() >= 8
                && fields[2].eq_ignore_ascii_case("udp")
                && fields[1] == "1"
                && fields[4].parse::<Ipv4Addr>().ok() == Some(expected)
                && fields[5].parse::<u16>().is_ok_and(|port| port != 0)
                && fields[6..8] == ["typ", "host"],
            "unexpected candidate outside the approved overlay IP: expected={expected}; component={:?} protocol={:?} address={:?} port={:?} type={:?}",
            fields.get(1), fields.get(2), fields.get(4), fields.get(5), fields.get(7),
        );
        candidates += 1;
    }
    ensure!((1..=16).contains(&candidates), "gathering produced no overlay candidates");
    ensure!(
        !sdp.lines().any(|line| line.starts_with("m=application")),
        "media-only fixture must not negotiate a data channel"
    );
    Ok(())
}

// Vendored WebRTC expands the same host socket into RTP and RTCP SDP lines
// even with rtcp-mux. Accept only exact overlay UDP socket mirrors locally,
// then send the strict component-1-only offer/answer expected by the probe.
fn normalize_local_rtcp_copy(sdp: &str, local: Ipv4Addr) -> Result<String> {
    ensure!(sdp.lines().any(|line| line == "a=rtcp-mux"), "expected RTCP mux");
    let candidates = sdp.lines().filter_map(|line| line.strip_prefix("a=candidate:"))
        .map(|line| line.split_whitespace().collect::<Vec<_>>()).collect::<Vec<_>>();
    let mut normalized = String::new();
    for line in sdp.lines() {
        if let Some(candidate) = line.strip_prefix("a=candidate:") {
            let fields = candidate.split_whitespace().collect::<Vec<_>>();
            if fields.get(1) == Some(&"2") {
                ensure!(fields.len() >= 8 && fields[2].eq_ignore_ascii_case("udp")
                    && fields[4].parse::<Ipv4Addr>().ok() == Some(local)
                    && fields[6..8] == ["typ", "host"]
                    && candidates.iter().any(|other| other.len() >= 8 && other[1] == "1"
                        && other[0] == fields[0] && other[2] == fields[2]
                        && other[4..8] == fields[4..8]),
                    "generated RTCP candidate does not mirror the authorized RTP socket");
                continue;
            }
        }
        normalized.push_str(line);
        normalized.push_str("\r\n");
    }
    check_overlay_sdp(&normalized, local)?;
    Ok(normalized)
}

async fn gather(
    peer: &RTCPeerConnection,
    description: RTCSessionDescription,
    local: Ipv4Addr,
) -> Result<RTCSessionDescription> {
    let mut done = peer.gathering_complete_promise().await;
    peer.set_local_description(description).await?;
    done.recv().await;
    let mut description = peer
        .local_description()
        .await
        .context("missing local SDP")?;
    description.sdp = normalize_local_rtcp_copy(&description.sdp, local)?;
    Ok(description)
}


async fn selected_pair(peer: &RTCPeerConnection, local: Ipv4Addr, remote: Ipv4Addr) -> Result<()> {
        let pair = peer.sctp().transport().ice_transport().get_selected_candidate_pair()
            .await.context("missing ICE pair")?;
        for (candidate, expected) in [(pair.local, local), (pair.remote, remote)] {
            ensure!(candidate.typ == RTCIceCandidateType::Host && candidate.address.parse::<Ipv4Addr>().ok() == Some(expected), "unexpected selected ICE path");
        }
        Ok(())
}
fn publish(dir: &Path, name: &str, value: &str) -> Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    fs::write(&tmp, value)?;
    fs::rename(tmp, dir.join(name))?;
    Ok(())
}
async fn wait_message(dir: &Path, name: &str) -> Result<String> {
    loop {
        match fs::read_to_string(dir.join(name)) {
            Ok(data) => { ensure!(data.len() < 65536, "oversized test handoff"); return Ok(data); }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => time::sleep(Duration::from_millis(25)).await,
            Err(e) => return Err(e.into()),
        }
    }
}
async fn exercise(peer: &RTCPeerConnection, role: &str, dir: &Path, local: Ipv4Addr, remote_ip: Ipv4Addr) -> Result<()> {
    if role == "host" {
        let track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability { mime_type: MIME_TYPE_VP8.to_owned(), clock_rate: 90_000, ..Default::default() },
            "synthetic-video".into(), "container-test".into()));
        let _sender = peer.add_track(track.clone()).await?;
        let offer = gather(peer, peer.create_offer(None).await?, local).await?;
        publish(dir, "offer", &offer.sdp)?;
        let answer = wait_message(dir, "answer").await?;
        check_overlay_sdp(&answer, remote_ip)?;
        peer.set_remote_description(RTCSessionDescription::answer(answer)?).await?;
        loop {
            if peer.sctp().transport().ice_transport().get_selected_candidate_pair().await.is_some() {
                selected_pair(peer, local, remote_ip).await?;
                break;
            }
            time::sleep(Duration::from_millis(25)).await;
        }
        let mut ticker = time::interval(Duration::from_millis(40));
        loop {
            tokio::select! {
                _ = ticker.tick() => track.write_sample(&Sample {
                    data: Bytes::from_static(FRAME), duration: Duration::from_millis(40), ..Default::default()
                }).await?,
                ack = wait_message(dir, "received") => { ensure!(ack? == "verified-vp8", "bad receipt"); break; }
            }
        }
        println!("PASS host: host-only overlay UDP ICE pair {local} -> {remote_ip}; receiver verified payload");
    } else {
        let (tx, mut rx) = mpsc::channel(1);
        peer.on_track(Box::new(move |track, _, _| {
            let tx = tx.clone();
            Box::pin(async move { let _ = tx.try_send(track); })
        }));
        let offer = wait_message(dir, "offer").await?;
        check_overlay_sdp(&offer, remote_ip)?;
        peer.set_remote_description(RTCSessionDescription::offer(offer)?).await?;
        let answer = gather(peer, peer.create_answer(None).await?, local).await?;
        publish(dir, "answer", &answer.sdp)?;
        let remote = rx.recv().await.context("missing track")?;
        ensure!(remote.codec().capability.mime_type.eq_ignore_ascii_case(MIME_TYPE_VP8), "unexpected codec");
        let (packet, _) = remote.read_rtp().await?;
        use webrtc::rtp::{codecs::vp8::Vp8Packet, packetizer::Depacketizer};
        ensure!(Vp8Packet::default().depacketize(&packet.payload)?.as_ref() == FRAME, "video payload differs");
        selected_pair(peer, local, remote_ip).await?;
        publish(dir, "verified", "verified-vp8")?;
        if dir.join("hold").is_file() {
            ensure!(wait_message(dir, "release").await? == "release", "bad group barrier");
        }
        publish(dir, "received", "verified-vp8")?;
        println!("PASS viewer: verified {} VP8 bytes, on a host-only overlay ICE pair {local} -> {remote_ip}", FRAME.len());
    }
    Ok(())
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let role = args.next().context("host|viewer argument")?;
    let role = role.to_str().context("invalid role")?;
    let dir = args.next().context("handoff directory argument")?;
    let local: Ipv4Addr = args.next().context("local test IP")?.to_str().context("invalid IP")?.parse()?;
    let remote: Ipv4Addr = args.next().context("remote test IP")?.to_str().context("invalid IP")?.parse()?;
    ensure!([local, remote].iter().all(|ip| ip.octets()[0..3] == [10, 252, 66]) && local != remote,
        "only this test's two private overlay endpoints are permitted");
    ensure!(matches!(role, "host" | "viewer") && args.next().is_none(), "usage: host|viewer handoff-directory local-ip remote-ip");
    let mut settings = SettingEngine::default();
    settings.set_ip_filter(Box::new(move |ip: IpAddr| ip == IpAddr::V4(local)));
    settings.set_network_types(vec![NetworkType::Udp4]);
    settings.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
    let mut media = MediaEngine::default();
    media.register_default_codecs()?;
    let api = APIBuilder::new()
        .with_setting_engine(settings)
        .with_media_engine(media)
        .build();
    let peer = api.new_peer_connection(RTCConfiguration::default()).await?;
    let result = time::timeout(LIMIT, exercise(&peer, role, Path::new(&dir), local, remote)).await;
    let closed = time::timeout(Duration::from_secs(3), peer.close()).await;
    result.context("container media test timed out")??;
    closed.context("peer shutdown timed out")??;
    Ok(())
}
