/// Implemented by the client and server specific parts of a [`PeerConnection`](super::PeerConnection), which hold the quinn connection.
pub trait DatagramLimit {
    /// See [`quinn::Connection::max_datagram_size`]. [`None`] if the connection is not established.
    fn quinn_max_datagram_size(&self) -> Option<usize>;
}
