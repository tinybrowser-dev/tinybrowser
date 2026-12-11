use crc32fast::hash as crc32;

pub(crate) enum Content<'a> {
    Stored(&'a [u8]),
    Deflated(&'a [u8]),
    Custom {
        method: u16,
        data: &'a [u8],
        payload: &'a [u8],
    },
}

impl Content<'_> {
    const fn method(&self) -> u16 {
        match self {
            Self::Stored(_) => 0,
            Self::Deflated(_) => 8,
            Self::Custom { method, .. } => *method,
        }
    }

    fn payload(&self) -> (Vec<u8>, &[u8]) {
        match self {
            Self::Stored(data) => ((*data).to_vec(), data),
            Self::Deflated(data) => (miniz_oxide::deflate::compress_to_vec(data, 6), data),
            Self::Custom { data, payload, .. } => ((*payload).to_vec(), data),
        }
    }
}

pub(crate) fn zip(entries: &[(&str, Content<'_>)]) -> Vec<u8> {
    let mut local = Vec::new();
    let mut central = Vec::new();
    for (name, content) in entries {
        let (payload, data) = content.payload();
        let offset = u32::try_from(local.len()).expect("offset");
        let crc = crc32(data);
        let size = u32::try_from(data.len()).expect("size");
        let payload_size = u32::try_from(payload.len()).expect("payload");
        let name_length = u16::try_from(name.len()).expect("name");
        let method = content.method();

        local.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        local.extend_from_slice(&20_u16.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(&method.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&payload_size.to_le_bytes());
        local.extend_from_slice(&size.to_le_bytes());
        local.extend_from_slice(&name_length.to_le_bytes());
        local.extend_from_slice(&0_u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        local.extend_from_slice(&payload);

        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&payload_size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_length.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }

    let count = u16::try_from(entries.len()).expect("count");
    let mut bytes = local;
    let directory_offset = u32::try_from(bytes.len()).expect("offset");
    bytes.extend_from_slice(&central);
    bytes.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(central.len()).expect("size").to_le_bytes());
    bytes.extend_from_slice(&directory_offset.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes
}
