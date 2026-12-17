//! Node allocation (REQ-NET-06).
//!
//! Every caller gets the lowest free node number from 1 to the configured
//! maximum. The number is held by a [`NodeLease`] and freed when the lease
//! is dropped, so a session that ends for any reason gives its node back.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use crate::connection::Transport;

/// A caller on a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    /// The node number, from 1.
    pub node: u16,
    /// How the caller connected.
    pub transport: Transport,
    /// The caller's address.
    pub peer: SocketAddr,
    /// When the node was allocated.
    pub since: SystemTime,
}

#[derive(Debug)]
struct Table {
    slots: Vec<Option<NodeInfo>>,
}

/// Hands out node numbers.
#[derive(Debug, Clone)]
pub struct NodeManager {
    table: Arc<Mutex<Table>>,
}

impl NodeManager {
    /// A manager for nodes 1 to `count`. The count is capped at 65535.
    #[must_use]
    pub fn new(count: usize) -> Self {
        let count = count.min(usize::from(u16::MAX));
        Self {
            table: Arc::new(Mutex::new(Table {
                slots: vec![None; count],
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The number of nodes.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.lock().slots.len()
    }

    /// The number of nodes in use.
    #[must_use]
    pub fn in_use(&self) -> usize {
        self.lock()
            .slots
            .iter()
            .filter(|slot| slot.is_some())
            .count()
    }

    /// Allocates the lowest free node, or returns `None` if every node is
    /// in use.
    #[must_use]
    pub fn allocate(&self, transport: Transport, peer: SocketAddr) -> Option<NodeLease> {
        let mut table = self.lock();
        let index = table.slots.iter().position(Option::is_none)?;
        let node = u16::try_from(index + 1).ok()?;
        table.slots[index] = Some(NodeInfo {
            node,
            transport,
            peer,
            since: SystemTime::now(),
        });
        Some(NodeLease {
            table: Arc::clone(&self.table),
            node,
        })
    }

    /// The callers online, in node order.
    #[must_use]
    pub fn online(&self) -> Vec<NodeInfo> {
        self.lock().slots.iter().flatten().cloned().collect()
    }
}

/// A node held by a caller; dropping it frees the node.
#[derive(Debug)]
pub struct NodeLease {
    table: Arc<Mutex<Table>>,
    node: u16,
}

impl NodeLease {
    /// The node number, from 1.
    #[must_use]
    pub const fn node(&self) -> u16 {
        self.node
    }
}

impl Drop for NodeLease {
    fn drop(&mut self) {
        let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = table.slots.get_mut(usize::from(self.node) - 1) {
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer() -> SocketAddr {
        SocketAddr::from(([192, 0, 2, 1], 4000))
    }

    #[test]
    fn allocates_lowest_free_and_reuses() {
        let nodes = NodeManager::new(3);
        let one = nodes.allocate(Transport::Telnet, peer()).unwrap();
        let two = nodes.allocate(Transport::Ssh, peer()).unwrap();
        let three = nodes.allocate(Transport::RLogin, peer()).unwrap();
        assert_eq!((one.node(), two.node(), three.node()), (1, 2, 3));
        assert_eq!(nodes.in_use(), 3);

        // Full: the caller gets the busy display.
        assert!(nodes.allocate(Transport::Telnet, peer()).is_none());

        drop(two);
        let online: Vec<u16> = nodes.online().iter().map(|info| info.node).collect();
        assert_eq!(online, [1, 3]);
        let again = nodes.allocate(Transport::Telnet, peer()).unwrap();
        assert_eq!(again.node(), 2);
        assert_eq!(nodes.online()[1].transport, Transport::Telnet);

        drop((one, again, three));
        assert_eq!(nodes.in_use(), 0);
        assert_eq!(nodes.capacity(), 3);
    }

    #[test]
    fn zero_nodes_is_always_busy() {
        let nodes = NodeManager::new(0);
        assert!(nodes.allocate(Transport::Telnet, peer()).is_none());
    }
}
