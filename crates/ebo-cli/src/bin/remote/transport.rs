//! Each channel is a bounded request and response over mutually
//! authenticated TLS. No pooled session can outlive a role change.
use super::*;
use config::{Endpoint, Server, Tls};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
    server::WebPkiClientVerifier,
};
use std::{
    net::{SocketAddr, TcpStream},
    path::Path,
    sync::Arc,
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(3);
const ALPN: &[u8] = b"ebo-remote/1";
type Certificate = CertificateDer<'static>;

pub fn certificate(path: &Path) -> Result<Certificate> {
    Certificate::from_pem_slice(&config::read(path, 64 << 10)?)
        .map_err(|_| "invalid certificate".into())
}

impl Tls {
    fn chain(&self) -> Result<Vec<Certificate>> {
        let data = config::read(&self.certificate, 64 << 10)?;
        Certificate::pem_slice_iter(&data)
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| "invalid certificate chain".into())
    }

    fn key(&self) -> Result<PrivateKeyDer<'static>> {
        PrivateKeyDer::from_pem_slice(&config::read(&self.key, 64 << 10)?)
            .map_err(|_| "invalid private key".into())
    }

    fn roots(&self) -> Result<RootCertStore> {
        let mut store = RootCertStore::empty();
        store
            .add(certificate(&self.ca)?)
            .map_err(|_| "invalid root")?;
        Ok(store)
    }

    pub fn client(&self) -> Result<Arc<ClientConfig>> {
        let mut client =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_protocol_versions(&[&rustls::version::TLS13])
                .map_err(|_| "TLS version")?
                .with_root_certificates(self.roots()?)
                .with_client_auth_cert(self.chain()?, self.key()?)
                .map_err(|_| "invalid client identity")?;
        client.alpn_protocols = vec![ALPN.to_vec()];
        client.resumption = rustls::client::Resumption::disabled();
        Ok(Arc::new(client))
    }
}

fn configure(socket: &TcpStream) -> Result<()> {
    socket
        .set_read_timeout(Some(TIMEOUT))
        .and_then(|()| socket.set_write_timeout(Some(TIMEOUT)))
        .and_then(|()| socket.set_nodelay(true))
        .map_err(|_| "socket configuration failed".into())
}

pub struct Acceptor {
    config: Arc<ServerConfig>,
    controller: Certificate,
    observers: Vec<Certificate>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Controller,
    Observer,
}

impl Acceptor {
    pub fn new(config: &Server) -> Result<Self> {
        let tls = &config.tls;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier =
            WebPkiClientVerifier::builder_with_provider(Arc::new(tls.roots()?), provider.clone())
                .build()
                .map_err(|_| "invalid client trust")?;
        let mut server = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| "TLS version")?
            .with_client_cert_verifier(verifier)
            .with_single_cert(tls.chain()?, tls.key()?)
            .map_err(|_| "invalid server identity")?;
        server.alpn_protocols = vec![ALPN.to_vec()];
        server.send_tls13_tickets = 0;
        let controller = certificate(&config.controller)?;
        let observers = config
            .observers
            .iter()
            .map(|p| certificate(p))
            .collect::<Result<Vec<_>>>()?;
        if observers.contains(&controller) {
            return Err("overlapping client roles".into());
        }
        Ok(Self {
            config: Arc::new(server),
            controller,
            observers,
        })
    }

    pub fn accept(
        &self,
        mut socket: TcpStream,
        handle: impl FnOnce(Role, Request) -> Response,
    ) -> Result<()> {
        configure(&socket)?;
        let mut connection =
            ServerConnection::new(self.config.clone()).map_err(|_| "TLS initialization failed")?;
        connection
            .complete_io(&mut socket)
            .map_err(|_| "TLS authentication failed")?;
        if connection.alpn_protocol() != Some(ALPN) {
            return Err("protocol mismatch".into());
        }
        let cert = connection
            .peer_certificates()
            .and_then(|chain| chain.first())
            .ok_or("client certificate required")?;
        let role = if *cert == self.controller {
            Role::Controller
        } else if self.observers.contains(cert) {
            Role::Observer
        } else {
            return Err("unrecognized client".into());
        };
        let mut stream = StreamOwned::new(connection, socket);
        let request = receive(&mut stream)?;
        let response = handle(role, request);
        send(&mut stream, &response)
    }
}

#[derive(Clone)]
pub struct Connection {
    config: Arc<ClientConfig>,
    peer: Certificate,
    address: SocketAddr,
    name: ServerName<'static>,
}

impl Connection {
    pub fn new(config: Arc<ClientConfig>, worker: &Endpoint) -> Result<Self> {
        let name =
            ServerName::try_from(worker.server_name.clone()).map_err(|_| "invalid server name")?;
        Ok(Self {
            config,
            peer: certificate(&worker.certificate)?,
            address: worker.address,
            name,
        })
    }

    pub fn request(&self, message: &Request) -> Result<Response> {
        let mut socket =
            TcpStream::connect_timeout(&self.address, TIMEOUT).map_err(|_| "worker unavailable")?;
        configure(&socket)?;
        let mut connection = ClientConnection::new(self.config.clone(), self.name.clone())
            .map_err(|_| "TLS initialization failed")?;
        connection
            .complete_io(&mut socket)
            .map_err(|_| "worker authentication failed")?;
        if connection.alpn_protocol() != Some(ALPN)
            || connection
                .peer_certificates()
                .and_then(|chain| chain.first())
                != Some(&self.peer)
        {
            return Err("unexpected worker or protocol".into());
        }
        let mut stream = StreamOwned::new(connection, socket);
        send(&mut stream, message)?;
        receive(&mut stream)
    }
}
