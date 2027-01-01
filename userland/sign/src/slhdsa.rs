use crate::sha2::Sha256;

pub const SLH_PUBLIC_KEY_BYTES: usize = 2 * N;
pub const SLH_SECRET_SEED_BYTES: usize = 3 * N;
pub const SLH_SIGNATURE_BYTES: usize = N * (1 + FORS_NODES + LAYERS * (CHAINS + LAYER_HEIGHT));

const N: usize = 16;
const LAYERS: usize = 7;
const LAYER_HEIGHT: usize = 9;
const FORS_TREES: usize = 14;
const FORS_HEIGHT: usize = 12;
const FORS_NODES: usize = FORS_TREES * (1 + FORS_HEIGHT);
const MESSAGE_CHAINS: usize = 2 * N;
const CHAINS: usize = MESSAGE_CHAINS + 3;
const LAST_STEP: u32 = 15;
const HASH_BLOCK: usize = 64;
const DIGEST: usize = 32;
const FORS_DIGEST: usize = (FORS_TREES * FORS_HEIGHT).div_ceil(8);
const TREE_DIGEST: usize = 7;
const LEAF_DIGEST: usize = 2;
const MESSAGE_DIGEST: usize = FORS_DIGEST + TREE_DIGEST + LEAF_DIGEST;
const TREE_BITS: u32 = (LAYER_HEIGHT * (LAYERS - 1)) as u32;
const PURE_WITHOUT_CONTEXT: [u8; 2] = [0, 0];

type Node = [u8; N];

#[derive(Clone, Copy)]
enum Purpose {
    ChainStep = 0,
    ChainEnds = 1,
    Tree = 2,
    ForsTree = 3,
    ForsRoots = 4,
    ChainSecret = 5,
    ForsSecret = 6,
}

#[derive(Clone, Copy)]
struct Place {
    layer: u8,
    tree: u64,
    pair: u32,
}

impl Place {
    fn address(self, purpose: Purpose, second: u32, third: u32) -> [u8; 22] {
        let pair = match purpose {
            Purpose::Tree => 0,
            _ => self.pair,
        };
        let mut out = [0; 22];
        out[0] = self.layer;
        out[1..9].copy_from_slice(&self.tree.to_be_bytes());
        out[9] = purpose as u8;
        out[10..14].copy_from_slice(&pair.to_be_bytes());
        out[14..18].copy_from_slice(&second.to_be_bytes());
        out[18..22].copy_from_slice(&third.to_be_bytes());
        out
    }
}

fn shortened(digest: [u8; DIGEST]) -> Node {
    core::array::from_fn(|i| digest[i])
}

struct Hasher(Sha256);

impl Hasher {
    fn new(public_seed: &Node) -> Self {
        let mut begun = Sha256::new();
        begun.update(public_seed);
        begun.update(&[0; HASH_BLOCK - N]);
        Self(begun)
    }

    fn hash(&self, address: [u8; 22], parts: &[Node]) -> Node {
        let mut hash = self.0.clone();
        hash.update(&address);
        hash.update(parts.as_flattened());
        shortened(hash.finish())
    }

    fn chain(&self, place: Place, chain: usize, mut value: Node, steps: core::ops::Range<u32>) -> Node {
        for step in steps {
            value = self.hash(place.address(Purpose::ChainStep, chain as u32, step), &[value]);
        }
        value
    }

    fn climb(&self, mut node: Node, mut index: u32, path: &[Node], address: impl Fn(u32, u32) -> [u8; 22]) -> Node {
        for (height, other) in (1..).zip(path) {
            let pair = match index & 1 {
                0 => [node, *other],
                _ => [*other, node],
            };
            index >>= 1;
            node = self.hash(address(height, index), &pair);
        }
        node
    }
}

fn steps(message: &Node) -> [u32; CHAINS] {
    let digit = |i: usize| u32::from(message[i / 2] >> (4 * (1 - i % 2)) & 0xf);
    let sum: u32 = (0..MESSAGE_CHAINS).map(|i| LAST_STEP - digit(i)).sum();
    core::array::from_fn(|i| match i.checked_sub(MESSAGE_CHAINS) {
        None => digit(i),
        Some(at) => sum >> (4 * (CHAINS - MESSAGE_CHAINS - 1 - at)) & 0xf,
    })
}

struct Target {
    fors: [u32; FORS_TREES],
    tree: u64,
    leaf: u32,
}

fn target(randomizer: &Node, public: &[u8; SLH_PUBLIC_KEY_BYTES], message: &[u8]) -> Target {
    let mut inner = Sha256::new();
    for part in [randomizer, public.as_slice(), &PURE_WITHOUT_CONTEXT, message] {
        inner.update(part);
    }
    let inner = inner.finish();
    let mut outer = Sha256::new();
    for part in [randomizer, &public[..N], &inner, &0_u32.to_be_bytes()] {
        outer.update(part);
    }
    let digest = outer.finish();
    let number = |bytes: &[u8]| bytes.iter().fold(0, |sum: u64, byte| sum << 8 | u64::from(*byte));
    let bit = |at: usize| u32::from(digest[at / 8] >> (7 - at % 8) & 1);
    let (_, rest) = digest[..MESSAGE_DIGEST].split_at(FORS_DIGEST);
    let (tree, leaf) = rest.split_at(TREE_DIGEST);
    Target {
        fors: core::array::from_fn(|i| (i * FORS_HEIGHT..(i + 1) * FORS_HEIGHT).fold(0, |sum, at| sum << 1 | bit(at))),
        tree: number(tree) & ((1 << TREE_BITS) - 1),
        leaf: number(leaf) as u32 & ((1 << LAYER_HEIGHT) - 1),
    }
}

impl Target {
    fn places(&self) -> impl Iterator<Item = Place> {
        let (mut tree, mut pair) = (self.tree, self.leaf);
        (0..LAYERS as u8).map(move |layer| {
            let place = Place { layer, tree, pair };
            pair = tree as u32 & ((1 << LAYER_HEIGHT) - 1);
            tree >>= LAYER_HEIGHT;
            place
        })
    }

    fn fors_place(&self) -> Place {
        Place {
            layer: 0,
            tree: self.tree,
            pair: self.leaf,
        }
    }
}

pub fn slh_verify(public: &[u8; SLH_PUBLIC_KEY_BYTES], message: &[u8], signature: &[u8; SLH_SIGNATURE_BYTES]) -> bool {
    let (nodes, _) = signature.as_chunks::<N>();
    let (keys, _) = public.as_chunks::<N>();
    let hasher = Hasher::new(&keys[0]);
    let target = target(&nodes[0], public, message);
    let (fors, layers) = nodes[1..].split_at(FORS_NODES);
    let place = target.fors_place();
    let mut roots = [[0; N]; FORS_TREES];
    for (i, (root, part)) in roots
        .iter_mut()
        .zip(fors.as_chunks::<{ 1 + FORS_HEIGHT }>().0)
        .enumerate()
    {
        let index = target.fors[i];
        let first = (i as u32) << FORS_HEIGHT;
        let leaf = hasher.hash(place.address(Purpose::ForsTree, 0, first + index), &part[..1]);
        *root = hasher.climb(leaf, index, &part[1..], |height, at| {
            place.address(Purpose::ForsTree, height, (first >> height) + at)
        });
    }
    let mut node = hasher.hash(place.address(Purpose::ForsRoots, 0, 0), &roots);
    for (place, part) in target.places().zip(layers.as_chunks::<{ CHAINS + LAYER_HEIGHT }>().0) {
        let (chains, path) = part.split_at(CHAINS);
        let steps = steps(&node);
        let ends: [Node; CHAINS] = core::array::from_fn(|i| hasher.chain(place, i, chains[i], steps[i]..LAST_STEP));
        let leaf = hasher.hash(place.address(Purpose::ChainEnds, 0, 0), &ends);
        node = hasher.climb(leaf, place.pair, path, |height, at| {
            place.address(Purpose::Tree, height, at)
        });
    }
    crate::equal_in_constant_time(&node, &keys[1])
}

pub struct SlhKey {
    secret_seed: Node,
    randomizer_key: Node,
    public: [u8; SLH_PUBLIC_KEY_BYTES],
    hasher: Hasher,
}

fn grow<const HEIGHT: usize>(
    wanted: u32,
    leaf: impl Fn(u32) -> Node,
    join: impl Fn(u32, u32, [Node; 2]) -> Node,
) -> (Node, [Node; HEIGHT]) {
    let (mut waiting, mut path) = ([[0; N]; HEIGHT], [[0; N]; HEIGHT]);
    let mut root = [0; N];
    for first in 0..1_u32 << HEIGHT {
        let (mut node, mut index) = (leaf(first), first);
        for level in 0..HEIGHT {
            if index ^ 1 == wanted >> level {
                path[level] = node;
            }
            if index & 1 == 0 {
                waiting[level] = node;
                break;
            }
            index >>= 1;
            node = join(level as u32 + 1, index, [waiting[level], node]);
            if level + 1 == HEIGHT {
                root = node;
            }
        }
    }
    (root, path)
}

fn keyed_hash(key: &Node, parts: &[&[u8]]) -> Node {
    let pad = |byte: u8| -> [u8; HASH_BLOCK] { core::array::from_fn(|i| key.get(i).unwrap_or(&0) ^ byte) };
    let mut inner = Sha256::new();
    inner.update(&pad(0x36));
    parts.iter().for_each(|part| inner.update(part));
    let mut outer = Sha256::new();
    outer.update(&pad(0x5c));
    outer.update(&inner.finish());
    shortened(outer.finish())
}

struct Output<'a>(core::slice::IterMut<'a, Node>);

impl Output<'_> {
    fn put(&mut self, nodes: &[Node]) {
        nodes.iter().zip(&mut self.0).for_each(|(node, place)| *place = *node);
    }
}

impl SlhKey {
    pub fn new(seed: &[u8; SLH_SECRET_SEED_BYTES]) -> Self {
        let part = |at: usize| -> Node { core::array::from_fn(|i| seed[at * N + i]) };
        let public_seed = part(2);
        let mut key = Self {
            secret_seed: part(0),
            randomizer_key: part(1),
            public: [0; SLH_PUBLIC_KEY_BYTES],
            hasher: Hasher::new(&public_seed),
        };
        let top = Place {
            layer: LAYERS as u8 - 1,
            tree: 0,
            pair: 0,
        };
        let (root, _) = key.tree(top);
        key.public[..N].copy_from_slice(&public_seed);
        key.public[N..].copy_from_slice(&root);
        key
    }

    pub fn public(&self) -> &[u8; SLH_PUBLIC_KEY_BYTES] {
        &self.public
    }

    fn secret(&self, place: Place, purpose: Purpose, second: u32, third: u32) -> Node {
        self.hasher
            .hash(place.address(purpose, second, third), &[self.secret_seed])
    }

    fn chain(&self, place: Place, chain: usize, steps: u32) -> Node {
        let start = self.secret(place, Purpose::ChainSecret, chain as u32, 0);
        self.hasher.chain(place, chain, start, 0..steps)
    }

    fn tree(&self, place: Place) -> (Node, [Node; LAYER_HEIGHT]) {
        grow(
            place.pair,
            |pair| {
                let place = Place { pair, ..place };
                let ends: [Node; CHAINS] = core::array::from_fn(|i| self.chain(place, i, LAST_STEP));
                self.hasher.hash(place.address(Purpose::ChainEnds, 0, 0), &ends)
            },
            |height, at, pair| self.hasher.hash(place.address(Purpose::Tree, height, at), &pair),
        )
    }

    fn fors(&self, target: &Target, out: &mut Output) -> Node {
        let place = target.fors_place();
        let mut roots = [[0; N]; FORS_TREES];
        for (i, root) in roots.iter_mut().enumerate() {
            let first = (i as u32) << FORS_HEIGHT;
            let secret = |index: u32| self.secret(place, Purpose::ForsSecret, 0, first + index);
            let (top, path): (Node, [Node; FORS_HEIGHT]) = grow(
                target.fors[i],
                |index| {
                    let address = place.address(Purpose::ForsTree, 0, first + index);
                    self.hasher.hash(address, &[secret(index)])
                },
                |height, at, pair| {
                    let address = place.address(Purpose::ForsTree, height, (first >> height) + at);
                    self.hasher.hash(address, &pair)
                },
            );
            out.put(&[secret(target.fors[i])]);
            out.put(&path);
            *root = top;
        }
        self.hasher.hash(place.address(Purpose::ForsRoots, 0, 0), &roots)
    }

    pub fn sign(&self, message: &[u8]) -> [u8; SLH_SIGNATURE_BYTES] {
        let parts = [&self.public[..N], &PURE_WITHOUT_CONTEXT, message];
        let randomizer = keyed_hash(&self.randomizer_key, &parts);
        let target = target(&randomizer, &self.public, message);
        let mut signature = [0; SLH_SIGNATURE_BYTES];
        let (nodes, _) = signature.as_chunks_mut::<N>();
        let mut out = Output(nodes.iter_mut());
        out.put(&[randomizer]);
        let mut node = self.fors(&target, &mut out);
        for place in target.places() {
            let steps = steps(&node);
            out.put(&core::array::from_fn::<_, CHAINS, _>(|i| {
                self.chain(place, i, steps[i])
            }));
            let (root, path) = self.tree(place);
            out.put(&path);
            node = root;
        }
        signature
    }
}
