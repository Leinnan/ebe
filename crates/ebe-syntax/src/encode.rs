//! Compact binary encoding of green trees, used to persist syntax trees in the cache.
//!
//! Format (preorder): node = `0u8, kind:u16, child_count:u32, children...`;
//! token = `1u8, kind:u16, len:u32, utf8 bytes`. All integers are little endian.

use rowan::{GreenNode, GreenNodeBuilder, NodeOrToken};

pub fn encode_green(green: &GreenNode) -> Vec<u8> {
    let text_len: usize = green.text_len().into();
    let mut out = Vec::with_capacity(text_len.saturating_mul(3).max(64));
    encode_node(green, &mut out);
    out
}

fn encode_node(node: &rowan::GreenNodeData, out: &mut Vec<u8>) {
    out.push(0);
    out.extend_from_slice(&node.kind().0.to_le_bytes());
    out.extend_from_slice(&(node.children().len() as u32).to_le_bytes());
    for child in node.children() {
        match child {
            NodeOrToken::Node(n) => encode_node(n, out),
            NodeOrToken::Token(t) => {
                out.push(1);
                out.extend_from_slice(&t.kind().0.to_le_bytes());
                out.extend_from_slice(&(t.text().len() as u32).to_le_bytes());
                out.extend_from_slice(t.text().as_bytes());
            }
        }
    }
}

pub fn decode_green(bytes: &[u8]) -> Option<GreenNode> {
    crate::with_node_cache(|cache| {
        let mut builder = GreenNodeBuilder::with_cache(cache);
        let mut pos = 0;
        decode_element(bytes, &mut pos, &mut builder, true)?;
        if pos != bytes.len() {
            return None;
        }
        Some(builder.finish())
    })
}

fn read_u16(bytes: &[u8], pos: &mut usize) -> Option<u16> {
    let b = bytes.get(*pos..*pos + 2)?;
    *pos += 2;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    let b = bytes.get(*pos..*pos + 4)?;
    *pos += 4;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn decode_element(
    bytes: &[u8],
    pos: &mut usize,
    builder: &mut GreenNodeBuilder<'_>,
    must_be_node: bool,
) -> Option<()> {
    let tag = *bytes.get(*pos)?;
    *pos += 1;
    let kind = rowan::SyntaxKind(read_u16(bytes, pos)?);
    match tag {
        0 => {
            let count = read_u32(bytes, pos)?;
            builder.start_node(kind);
            for _ in 0..count {
                decode_element(bytes, pos, builder, false)?;
            }
            builder.finish_node();
        }
        1 if !must_be_node => {
            let len = read_u32(bytes, pos)? as usize;
            let text = std::str::from_utf8(bytes.get(*pos..*pos + len)?).ok()?;
            *pos += len;
            builder.token(kind, text);
        }
        _ => return None,
    }
    Some(())
}
