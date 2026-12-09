//! DRGinfo: destino da Central para concessoes e diretorio.
//! Somente dois destinos existem: o laboratorio (lista exata de lab_endpoint, HTTP, portas 32000-32999)
//! e a Central de producao (HTTPS fixo). Nao ha destino configuravel nem fallback entre eles.
use std::net::IpAddr;

/// Base fixa da Central de producao (Caddy publica somente as rotas de dispositivo).
pub const PRODUCTION_BASE: &str = "https://agentes.drginfo.com.br";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Central {
    Lab { host: IpAddr, port: u16 },
    Production,
}

impl Central {
    /// URL completa da rota. Laboratorio: mesmas guardas de host e porta das funcoes `_at`.
    pub fn url(&self, path: &str) -> Result<String, String> {
        match *self {
            Central::Lab { host, port } => {
                if !(32000..=32999).contains(&port) { return Err("invalid_lab_port".into()); }
                crate::lab_endpoint::check_lab_endpoint(&host.to_string()).map_err(str::to_owned)?;
                Ok(format!("http://{host}:{port}{path}"))
            }
            Central::Production => Ok(format!("{PRODUCTION_BASE}{path}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn production_is_fixed_https_and_lab_keeps_its_guards() {
        assert_eq!(Central::Production.url("/api/v2/access/grants").unwrap(),
            "https://agentes.drginfo.com.br/api/v2/access/grants");
        let lab = Central::Lab { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: 32000 };
        assert_eq!(lab.url("/x").unwrap(), "http://127.0.0.1:32000/x");
        assert!(Central::Lab { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port: 8780 }.url("/x").is_err());
        assert!(Central::Lab { host: IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), port: 32000 }.url("/x").is_err());
    }
}
