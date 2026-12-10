use std::{
    net::UdpSocket,
    thread,
    time::{Duration, Instant},
};

use csp_core::{header, pool, router};

const ADDRESS: u8 = 2;

fn main() -> std::io::Result<()> {
    let socket = UdpSocket::bind("127.0.0.1:9002")?;
    socket.set_nonblocking(true)?;

    let my_address = ADDRESS;
    let mut pool: pool::Pool<16, 256> = pool::Pool::new();
    let mut routing_table = router::RoutingTable::new();
    routing_table.set_route(1, router::InterfaceId(0));
    let mut router = router::Router::new(my_address, routing_table);

    let mut rx_buf = [0u8; 256];
    let mut last_send = Instant::now();
    let mut packet_counter: u8 = 0;

    loop {
        while let Ok((amt, _src)) = socket.recv_from(&mut rx_buf) {
            if let Some(idx) = pool.allocate() {
                if pool.write(&idx, &rx_buf[..amt]).is_ok() {
                    router.input(idx, &mut pool);
                } else {
                    pool.release(idx);
                }
            }
        }

        if last_send.elapsed() >= Duration::from_secs(2) {
            last_send = Instant::now();
            packet_counter = packet_counter.wrapping_add(1);

            if let Some(idx) = pool.allocate() {
                let header = header::Header {
                    priority: 2,
                    source: my_address,
                    destination: 1,
                    destination_port: 10,
                    source_port: 12,
                    flags: 0,
                };
                let payload = [packet_counter];

                let mut raw = [0u8; 7];
                raw[..4].copy_from_slice(&header.to_bytes());
                raw[4..].copy_from_slice(&payload);

                if pool.write(&idx, &raw).is_ok() {
                    router.input(idx, &mut pool);
                    println!("EPS queued telemetry packet #{packet_counter}");
                } else {
                    pool.release(idx);
                }
            }
        }

        while router.route_next(&mut pool) {}

        while let Some(idx) = router.pop_local() {
            println!("EPS received local packet: {:?}", pool.read(&idx));
            pool.release(idx);
        }

        while let Some(idx) = router.pop_tx() {
            let bytes = pool.read(&idx);
            let _ = socket.send_to(bytes, "127.0.0.1:9001");
            pool.release(idx);
        }

        thread::sleep(Duration::from_millis(10));
    }
}
