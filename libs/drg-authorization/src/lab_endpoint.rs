//! DRGinfo MEL023: endpoints de laboratorio permitidos para C2 (lista exata, nunca sub-rede).
//! Permitidos: loopback e o host libvirt 192.168.122.1. Qualquer outro IP, inclusive
//! 192.168.122.60 da VM, e recusado. A validacao criptografica nao depende deste endereco.
use std::net::{IpAddr, Ipv4Addr};

/// Host do laboratorio (libvirt) onde rodam Central, HBBS e HBBR.
pub const LIBVIRT_HOST: Ipv4Addr = Ipv4Addr::new(192, 168, 122, 1);

/// Aceita somente loopback ou LIBVIRT_HOST. Texto invalido ou outro endereco gera erro.
pub fn check_lab_endpoint(raw: &str) -> Result<IpAddr, &'static str> {
    let ip: Ipv4Addr = raw.parse().map_err(|_| "lab_endpoint_invalid")?;
    if ip.is_loopback() || ip == LIBVIRT_HOST {
        Ok(IpAddr::V4(ip))
    } else {
        Err("lab_endpoint_not_allowed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_loopback_and_libvirt_host() {
        assert_eq!(check_lab_endpoint("127.0.0.1"), Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert_eq!(check_lab_endpoint("192.168.122.1"), Ok(IpAddr::V4(LIBVIRT_HOST)));
    }

    #[test]
    fn refuses_rest_of_libvirt_subnet_and_other_addresses() {
        assert!(check_lab_endpoint("192.168.122.60").is_err());
        assert!(check_lab_endpoint("192.168.122.2").is_err());
        assert!(check_lab_endpoint("192.168.1.1").is_err());
        assert!(check_lab_endpoint("10.0.0.5").is_err());
        assert!(check_lab_endpoint("8.8.8.8").is_err());
        assert!(check_lab_endpoint("0.0.0.0").is_err());
        assert!(check_lab_endpoint("host.exemplo").is_err());
    }
}
