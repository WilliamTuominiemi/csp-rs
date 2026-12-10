use std::{net::UdpSocket, thread, time::Duration};

use csp_core::{header, pool, router};

const ADDRESS: u8 = 1;

fn main() -> std::io::Result<()> {
    let socket = UdpSocket::bind("127.0.0.1:9001")?;
    socket.set_nonblocking(true)?;

    let my_address = ADDRESS;
    let mut pool: pool::Pool<16, 256> = pool::Pool::new();
    let routing_table = router::RoutingTable::new();
    let mut router = router::Router::new(my_address, routing_table);

    let mut rx_buf = [0u8; 256];

    loop {
        while let Ok((amt, src)) = socket.recv_from(&mut rx_buf) {
            match pool.allocate() {
                Some(index) => {
                    if pool.write(&index, &rx_buf[..amt]).is_err() {
                        println!("Packet too large ({amt} bytes), dropping");
                        pool.release(index);
                    } else {
                        println!("RX {amt} bytes from {src}");
                        router.input(index, &mut pool);
                    }
                }
                None => println!("Pool full, dropping packet from {src}"),
            }
        }

        while router.route_next(&mut pool) {}

        while let Some(index) = router.pop_local() {
            let bytes = pool.read(&index);
            if let Some(&hdr_bytes) = bytes.first_chunk::<4>() {
                let hdr = header::Header::from_bytes(hdr_bytes);
                let payload = &bytes[4..];
                println!(
                    "LOCAL delivery from node {} on port {}: {:?}",
                    hdr.source, hdr.destination_port, payload
                );
            }
            pool.release(index);
        }

        while let Some(index) = router.pop_tx() {
            let bytes = pool.read(&index);
            let _ = socket.send_to(bytes, "127.0.0.1:9003");
            pool.release(index);
        }

        thread::sleep(Duration::from_millis(10));
    }
}
