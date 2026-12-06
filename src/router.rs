use crate::{
    circular_buffer::CircularBuffer,
    header::Header,
    pool::{BufferIndex, Pool},
};

#[derive(Copy, Clone)]
pub struct InterfaceId(pub usize);

pub struct RoutingTable {
    routes: [Option<InterfaceId>; 32],
    default_route: Option<InterfaceId>,
}

impl RoutingTable {
    pub fn new() -> RoutingTable {
        RoutingTable {
            routes: [None; 32],
            default_route: None,
        }
    }

    pub fn set_route(&mut self, node: u8, interface: InterfaceId) {
        if node < 32 {
            self.routes[node as usize] = Some(interface)
        }
    }

    pub fn lookup(&self, destination_node: u8) -> Option<InterfaceId> {
        if destination_node >= 32 {
            return None;
        }

        self.routes[destination_node as usize].or(self.default_route)
    }

    pub fn set_default_route(&mut self, interface: InterfaceId) {
        self.default_route = Some(interface);
    }
}

pub struct Router {
    my_address: u8,
    routing_table: RoutingTable,
    rx_queue: CircularBuffer<BufferIndex, 16>,
    local_queue: CircularBuffer<BufferIndex, 16>,
    tx_queue: CircularBuffer<BufferIndex, 16>,
}

impl Router {
    pub fn new(my_address: u8, routing_table: RoutingTable) -> Router {
        Router {
            my_address,
            routing_table,
            rx_queue: CircularBuffer::new(),
            local_queue: CircularBuffer::new(),
            tx_queue: CircularBuffer::new(),
        }
    }

    pub fn input<const N: usize, const MTU: usize>(
        &mut self,
        index: BufferIndex,
        pool: &mut Pool<N, MTU>,
    ) {
        if let Err(returned_index) = self.rx_queue.push(index) {
            pool.release(returned_index);
        }
    }

    pub fn route_next<const N: usize, const MTU: usize>(
        &mut self,
        pool: &mut Pool<N, MTU>,
    ) -> bool {
        let next_index = match self.rx_queue.pop() {
            None => return false,
            Some(index) => index,
        };

        let Some(&header_bytes) = pool.read(&next_index).first_chunk::<4>() else {
            pool.release(next_index);
            return true;
        };

        let header = Header::from_bytes(header_bytes);

        let destination = header.destination;

        if destination == self.my_address {
            if let Err(returned_index) = self.local_queue.push(next_index) {
                pool.release(returned_index);
            }
        } else {
            match self.routing_table.lookup(destination) {
                Some(_) => {
                    if let Err(returned_index) = self.tx_queue.push(next_index) {
                        pool.release(returned_index);
                    }
                }
                None => pool.release(next_index),
            }
        }

        true
    }

    pub fn pop_local(&mut self) -> Option<BufferIndex> {
        self.local_queue.pop()
    }

    pub fn pop_tx(&mut self) -> Option<BufferIndex> {
        self.tx_queue.pop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_packet<const N: usize, const MTU: usize>(
        pool: &mut Pool<N, MTU>,
        src: u8,
        dst: u8,
        payload: &[u8],
    ) -> BufferIndex {
        let idx = pool.allocate().expect("pool exhausted in test");

        let header = Header {
            priority: 0,
            source: src,
            destination: dst,
            destination_port: 1,
            source_port: 2,
            flags: 0,
        };

        let len = 4 + payload.len();
        let mut buf = [0u8; MTU];
        assert!(len <= MTU, "packet larger than MTU in test");
        buf[..4].copy_from_slice(&header.to_bytes());
        buf[4..len].copy_from_slice(payload);

        pool.write(&idx, &buf[..len])
            .expect("pool write failed in test");
        idx
    }

    #[test]
    fn test_local_delivery() {
        let mut pool: Pool<3, 8> = Pool::new();
        let routing_table = RoutingTable::new();
        let my_address = 1;

        let mut router = Router::new(my_address, routing_table);

        let payload = [1, 1, 1, 1];
        let packet = make_packet(&mut pool, 2, my_address, &payload);

        router.input(packet, &mut pool);
        assert!(router.route_next(&mut pool));

        let delivered = router.pop_local().expect("expected packet in local_queue");
        assert_eq!(router.pop_tx(), None);
        assert!(!router.route_next(&mut pool));

        let raw = pool.read(&delivered);
        assert_eq!(&raw[4..], &payload);
        pool.release(delivered);
    }

    #[test]
    fn test_packet_forwarding() {
        let mut pool: Pool<3, 8> = Pool::new();
        let mut routing_table = RoutingTable::new();
        let my_address = 1;
        let destination = 8;
        routing_table.set_route(destination, InterfaceId(0));

        let mut router = Router::new(my_address, routing_table);

        let payload = [1, 2, 3, 4];
        let packet = make_packet(&mut pool, 2, destination, &payload);

        router.input(packet, &mut pool);
        assert!(router.route_next(&mut pool));

        let delivered = router.pop_tx().expect("expected packet in tx_queue");
        assert_eq!(router.pop_local(), None);
        assert!(!router.route_next(&mut pool));

        let raw = pool.read(&delivered);
        assert_eq!(&raw[4..], &payload);
        pool.release(delivered);
    }

    #[test]
    fn test_not_routable_packet() {
        let mut pool: Pool<1, 8> = Pool::new();
        let routing_table = RoutingTable::new();
        let my_address = 1;

        let mut router = Router::new(my_address, routing_table);

        let payload = [4, 0, 0, 0];
        let packet = make_packet(&mut pool, 2, 25, &payload);
        assert_eq!(pool.allocate(), None);

        router.input(packet, &mut pool);
        assert!(router.route_next(&mut pool));

        assert_eq!(router.pop_local(), None);
        assert_eq!(router.pop_tx(), None);
        pool.allocate().expect("expected empty slot");
    }

    #[test]
    fn test_malformed_packet() {
        let mut pool: Pool<1, 16> = Pool::new();
        let routing_table = RoutingTable::new();
        let my_address = 1;

        let mut router = Router::new(my_address, routing_table);

        let packet = pool.allocate().unwrap();
        pool.write(&packet, &[0x06, 0x09]).unwrap();

        router.input(packet, &mut pool);
        assert!(router.route_next(&mut pool));

        assert_eq!(router.pop_local(), None);
        assert_eq!(router.pop_tx(), None);
        pool.allocate().expect("expected empty slot");
    }
}
