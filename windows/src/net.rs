//! Сетевые адаптеры, правило «только своя сеть» и объявление компьютера через mDNS.

use std::{ffi::c_void, net::Ipv4Addr, ptr};
use windows::{
    Win32::{
        Foundation::{DNS_REQUEST_PENDING, ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS},
        NetworkManagement::{
            Dns::{
                DNS_QUERY_REQUEST_VERSION1, DNS_SERVICE_INSTANCE, DNS_SERVICE_REGISTER_REQUEST, DnsServiceConstructInstance, DnsServiceDeRegister,
                DnsServiceFreeInstance, DnsServiceRegister,
            },
            IpHelper::{
                GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
                IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, IF_TYPE_SOFTWARE_LOOPBACK, IP_ADAPTER_ADDRESSES_LH,
            },
            Ndis::IfOperStatusUp,
        },
        Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKET_ADDRESS},
        System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW},
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

#[derive(Clone, PartialEq)]
pub struct Adapter {
    pub index: u32,
    /// GUID адаптера, тот же идентификатор хранится в настройках версий 1.0.x.
    pub id: String,
    pub name: String,
    /// Адреса IPv4 с длиной префикса подсети.
    pub addresses: Vec<(Ipv4Addr, u8)>,
    /// Ethernet или Wi-Fi с частным адресом и шлюзом, то есть домашняя сеть, а не VPN или виртуальная машина.
    pub home: bool,
}

impl Adapter {
    pub fn hosts(&self) -> Vec<String> {
        self.addresses.iter().map(|(ip, _)| ip.to_string()).collect()
    }
}

/// Включённые адаптеры с пригодным IPv4; домашняя сеть первой, затем остальные частные.
pub fn adapters() -> Vec<Adapter> {
    #[cfg(not(feature = "demo"))]
    let mut adapters = read_adapters();
    #[cfg(feature = "demo")]
    let mut adapters = vec![crate::demo::adapter()];
    adapters.sort_by_key(|a| (!a.home, !a.addresses.iter().any(|(ip, _)| ip.is_private())));
    adapters
}

fn read_adapters() -> Vec<Adapter> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024;
    let mut buffer: Vec<u64>;
    loop {
        buffer = vec![0; (size as usize).div_ceil(8)];
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        match unsafe { GetAdaptersAddresses(AF_INET.0.into(), flags, None, Some(first), &mut size) } {
            code if code == ERROR_SUCCESS.0 => break,
            code if code == ERROR_BUFFER_OVERFLOW.0 => continue,
            _ => return Vec::new(),
        }
    }
    let mut found = Vec::new();
    let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while let Some(raw) = unsafe { next.as_ref() } {
        next = raw.Next;
        if raw.OperStatus != IfOperStatusUp || raw.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
            continue;
        }
        let mut addresses = Vec::new();
        let mut unicast = raw.FirstUnicastAddress;
        while let Some(item) = unsafe { unicast.as_ref() } {
            unicast = item.Next;
            if let Some(ip) = ipv4(&item.Address).filter(|&ip| usable(ip)) {
                addresses.push((ip, item.OnLinkPrefixLength));
            }
        }
        if addresses.is_empty() {
            continue;
        }
        let mut gateway = raw.FirstGatewayAddress;
        let mut has_gateway = false;
        while let Some(item) = unsafe { gateway.as_ref() } {
            gateway = item.Next;
            has_gateway |= ipv4(&item.Address).is_some_and(|ip| !ip.is_unspecified());
        }
        let physical = matches!(raw.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211);
        found.push(Adapter {
            index: unsafe { raw.Anonymous1.Anonymous.IfIndex },
            id: unsafe { raw.AdapterName.to_string() }.unwrap_or_default(),
            name: unsafe { raw.FriendlyName.to_string() }.unwrap_or_default(),
            home: physical && has_gateway && addresses.iter().any(|(ip, _)| ip.is_private()),
            addresses,
        });
    }
    found
}

fn ipv4(address: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    let socket = unsafe { address.lpSockaddr.as_ref() }.filter(|a| a.sa_family == AF_INET)?;
    let v4 = unsafe { &*ptr::from_ref(socket).cast::<SOCKADDR_IN>() };
    Some(Ipv4Addr::from(unsafe { v4.sin_addr.S_un.S_addr }.to_ne_bytes()))
}

fn usable(ip: Ipv4Addr) -> bool {
    (1..224).contains(&ip.octets()[0]) && !ip.is_loopback()
}

fn is_lan(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// Чужие сети вне частных диапазонов (например, Radmin VPN) открыты только через адаптер,
/// выбранный при сопряжении, и только для его подсети.
pub fn is_allowed(local: Ipv4Addr, remote: Ipv4Addr, interface_allowed: impl Fn(&str) -> bool) -> bool {
    if local.is_loopback() || remote.is_loopback() {
        return local.is_loopback() && remote.is_loopback();
    }
    (is_lan(local) && is_lan(remote))
        || read_adapters().iter().any(|adapter| {
            adapter.addresses.iter().any(|&(ip, prefix)| ip == local && same_subnet(local, remote, prefix)) && interface_allowed(&adapter.id)
        })
}

fn same_subnet(local: Ipv4Addr, remote: Ipv4Addr, prefix: u8) -> bool {
    let mask = u32::MAX.checked_shl(32 - u32::from(prefix.min(32))).unwrap_or(0);
    prefix >= 8 && usable(remote) && u32::from(local) & mask == u32::from(remote) & mask
}

/// Запись `_pcremote._tcp` у системного mDNS-ответчика Windows. Снимается при удалении объекта.
pub struct Advertisement {
    instance: *mut DNS_SERVICE_INSTANCE,
    /// Что объявлено: номер адаптера, имя и порт.
    published: (u32, String, u16),
}

// Указатель принадлежит только этому объекту, а dnsapi не привязан к потоку.
unsafe impl Send for Advertisement {}

impl Advertisement {
    /// Обновляет запись, если изменились сеть, имя или порт; без домашней сети снимает её.
    pub fn refresh(current: &mut Option<Self>, computer_id: &str, name: &str, port: u16, fingerprint: &str) {
        let wanted = adapters().iter().find(|a| a.home).map(|home| (home.index, name.to_owned(), port));
        if current.as_ref().map(|a| &a.published) != wanted.as_ref() {
            *current = None;
            *current = wanted.and_then(|published| Self::publish(published, computer_id, fingerprint));
        }
    }

    fn publish(published: (u32, String, u16), computer_id: &str, fingerprint: &str) -> Option<Self> {
        let (_, name, port) = &published;
        let short: String = computer_id.chars().take(8).collect();
        let service = HSTRING::from(format!("PC Remote {short}._pcremote._tcp.local"));
        // Адрес по настоящему имени компьютера Windows сообщает сама, и он всегда свежий.
        let host = HSTRING::from(format!("{}.local", host_name()?));
        let keys = ["id", "name", "cert"].map(HSTRING::from);
        let values = [computer_id, name, fingerprint].map(HSTRING::from);
        let keys = keys.each_ref().map(|s| PCWSTR(s.as_ptr()));
        let values = values.each_ref().map(|s| PCWSTR(s.as_ptr()));
        let instance =
            unsafe { DnsServiceConstructInstance(&service, &host, None, None, *port, 0, 0, keys.len() as u32, keys.as_ptr(), values.as_ptr()) };
        if instance.is_null() {
            return None;
        }
        let advertisement = Self { instance, published };
        let status = unsafe { DnsServiceRegister(&advertisement.request(), None) };
        (status == DNS_REQUEST_PENDING as u32).then_some(advertisement)
    }

    fn request(&self) -> DNS_SERVICE_REGISTER_REQUEST {
        DNS_SERVICE_REGISTER_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION1.0,
            InterfaceIndex: self.published.0,
            pServiceInstance: self.instance,
            pRegisterCompletionCallback: Some(registered),
            ..Default::default()
        }
    }
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        unsafe {
            DnsServiceDeRegister(&self.request(), None);
            DnsServiceFreeInstance(self.instance);
        }
    }
}

fn host_name() -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut length = buffer.len() as u32;
    unsafe { GetComputerNameExW(ComputerNameDnsHostname, Some(PWSTR(buffer.as_mut_ptr())), &mut length) }.ok()?;
    String::from_utf16(&buffer[..length as usize]).ok()
}

unsafe extern "system" fn registered(_status: u32, _context: *const c_void, instance: *const DNS_SERVICE_INSTANCE) {
    if !instance.is_null() {
        unsafe { DnsServiceFreeInstance(instance) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(local: &str, remote: &str) -> bool {
        is_allowed(local.parse().unwrap(), remote.parse().unwrap(), |_| false)
    }

    #[test]
    fn only_local_addresses_are_allowed() {
        for remote in ["192.168.1.2", "10.2.3.4", "172.31.0.2", "169.254.1.1"] {
            assert!(allowed("192.168.1.10", remote), "{remote}");
        }
        for remote in ["172.32.0.1", "26.1.2.3", "8.8.8.8", "127.0.0.1", "0.0.0.0"] {
            assert!(!allowed("192.168.1.10", remote), "{remote}");
        }
        assert!(allowed("127.0.0.1", "127.0.0.1"));
        assert!(!allowed("127.0.0.1", "192.168.1.2"));
    }

    #[test]
    fn selected_network_is_limited_to_its_subnet() {
        let same = |local: &str, remote: &str, prefix| same_subnet(local.parse().unwrap(), remote.parse().unwrap(), prefix);
        assert!(same("26.1.2.3", "26.9.8.7", 8));
        assert!(!same("26.1.2.3", "26.9.8.7", 0));
        assert!(!same("26.1.2.3", "27.1.2.3", 8));
        assert!(!same("26.1.2.3", "26.1.3.3", 24));
    }

    /// Держит запись в сети двадцать секунд, чтобы её можно было найти с другого устройства.
    #[test]
    #[ignore = "объявляет компьютер в настоящей сети"]
    fn advertises_computer() {
        let mut advertisement = None;
        Advertisement::refresh(&mut advertisement, "0123456789abcdef0123456789abcdef", "Домашний ПК", 39821, &"ab".repeat(32));
        assert!(advertisement.is_some(), "адаптеры: {:?}", adapters().iter().map(|a| (&a.name, a.hosts(), a.home)).collect::<Vec<_>>());
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
}
