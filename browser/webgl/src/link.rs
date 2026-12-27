use crate::ir::{Module, Role, Ty};

const MAX_SLOTS: u32 = 1024;
const MAX_SAMPLERS: usize = 16;
const MAX_VARYINGS: usize = 60;
const MAX_INPUTS: u32 = 16;

#[derive(Clone, Debug)]
pub struct Uniform {
    pub name: String,
    pub ty: Ty,
    pub slot: u32,
}

#[derive(Clone, Debug)]
pub struct Sampler {
    pub name: String,
    pub count: u32,
    pub first: usize,
    pub is_cube: bool,
}

#[derive(Clone, Debug)]
pub struct Input {
    pub name: String,
    pub ty: Ty,
    pub location: u32,
}

#[derive(Clone, Debug)]
pub struct Varying {
    pub name: String,
    pub ty: Ty,
}

#[derive(Debug)]
pub struct Linked {
    pub vertex: Module,
    pub fragment: Module,
    pub uniforms: Vec<Uniform>,
    pub samplers: Vec<Sampler>,
    pub inputs: Vec<Input>,
    pub varyings: Vec<Varying>,
    pub slots: u32,
    pub sampler_count: usize,
    pub varying_width: usize,
}

fn agrees(a: &Ty, b: &Ty) -> bool {
    match (a, b) {
        (Ty::Struct(a), Ty::Struct(b)) => {
            a.fields.len() == b.fields.len()
                && a.fields
                    .iter()
                    .zip(&b.fields)
                    .all(|(a, b)| a.0 == b.0 && agrees(&a.1, &b.1))
        }
        (Ty::Array(a, n), Ty::Array(b, m)) => n == m && agrees(a, b),
        (a, b) => a == b,
    }
}

pub fn columns(ty: &Ty) -> (u32, u8) {
    match ty {
        Ty::Matrix(n) => (u32::from(*n), *n),
        ty => (1, ty.width() as u8),
    }
}

pub fn link(vertex: Module, fragment: Module, bound: &[(String, u32)]) -> Result<Linked, String> {
    let mut own = Linked {
        uniforms: Vec::new(),
        samplers: Vec::new(),
        inputs: Vec::new(),
        varyings: Vec::new(),
        slots: 1,
        sampler_count: 0,
        varying_width: 0,
        vertex: Module::default(),
        fragment: Module::default(),
    };
    for var in vertex.vars.iter().chain(&fragment.vars) {
        match var.role {
            Role::Uniform => own.add_uniform(&var.name, &var.ty)?,
            Role::Varying => {
                if let Some(known) = own.varyings.iter().find(|v| v.name == var.name) {
                    if !agrees(&known.ty, &var.ty) {
                        return Err(format!("the types of '{}' differ", var.name));
                    }
                    continue;
                }
                if !matches!(var.ty, Ty::Float | Ty::Vector(_) | Ty::Matrix(_)) {
                    return Err(format!("the type of '{}' is not supported", var.name));
                }
                own.varyings.push(Varying {
                    name: var.name.clone(),
                    ty: var.ty.clone(),
                });
                own.varying_width += var.ty.width();
            }
            _ => {}
        }
    }
    if own.varying_width > MAX_VARYINGS {
        return Err("there are too many varyings".into());
    }
    own.place_inputs(&vertex, bound)?;
    (own.vertex, own.fragment) = (vertex, fragment);
    Ok(own)
}

impl Linked {
    fn add_uniform(&mut self, name: &str, ty: &Ty) -> Result<(), String> {
        if ty.has_sampler() {
            let count = match ty {
                Ty::Sampler | Ty::Cube => 1,
                Ty::Array(inner, count) if matches!(**inner, Ty::Sampler | Ty::Cube) => *count,
                _ => return Err("textures inside structures are not supported".into()),
            };
            if self.samplers.iter().all(|s| s.name != name) {
                self.samplers.push(Sampler {
                    name: name.into(),
                    count,
                    first: self.sampler_count,
                    is_cube: matches!(ty, Ty::Cube) || matches!(ty, Ty::Array(inner, _) if **inner == Ty::Cube),
                });
                self.sampler_count += count as usize;
            }
            return match self.sampler_count <= MAX_SAMPLERS {
                true => Ok(()),
                false => Err("there are too many textures".into()),
            };
        }
        if let Some(known) = self.uniforms.iter().find(|u| u.name == name) {
            return match agrees(&known.ty, ty) {
                true => Ok(()),
                false => Err(format!("the types of '{name}' differ")),
            };
        }
        self.uniforms.push(Uniform {
            name: name.into(),
            ty: ty.clone(),
            slot: self.slots,
        });
        self.slots += ty.slots();
        match self.slots <= MAX_SLOTS {
            true => Ok(()),
            false => Err("there are too many uniforms".into()),
        }
    }

    fn place_inputs(&mut self, vertex: &Module, bound: &[(String, u32)]) -> Result<(), String> {
        let mut taken = [false; MAX_INPUTS as usize];
        let all: Vec<_> = vertex.vars.iter().filter(|v| v.role == Role::Attribute).collect();
        let place = |name: &str| bound.iter().rev().find(|b| b.0 == name).map(|b| b.1);
        for is_bound in [true, false] {
            for var in all.iter().filter(|v| place(&v.name).is_some() == is_bound) {
                let count = columns(&var.ty).0;
                let is_free = |at: u32| (at..at + count).all(|i| taken.get(i as usize) == Some(&false));
                let location = match place(&var.name) {
                    Some(at) => Some(at).filter(|at| is_free(*at)),
                    None => (0..MAX_INPUTS).find(|at| is_free(*at)),
                };
                let location = location.ok_or("the attributes do not fit")?;
                (location..location + count).for_each(|i| taken[i as usize] = true);
                self.inputs.push(Input {
                    name: var.name.clone(),
                    ty: var.ty.clone(),
                    location,
                });
            }
        }
        Ok(())
    }

    pub fn cubes(&self) -> u32 {
        let own = self.samplers.iter().filter(|s| s.is_cube);
        own.flat_map(|s| s.first..s.first + s.count as usize)
            .fold(0, |all, unit| all | 1 << unit)
    }

    pub fn slot_of(&self, name: &str) -> u32 {
        self.uniforms.iter().find(|u| u.name == name).map_or(0, |u| u.slot)
    }

    pub fn sampler_of(&self, name: &str) -> usize {
        self.samplers.iter().find(|s| s.name == name).map_or(0, |s| s.first)
    }

    pub fn find(&self, path: &str) -> Option<(u32, Ty)> {
        let end = path.find(['[', '.']).unwrap_or(path.len());
        let own = self.uniforms.iter().find(|u| u.name == path[..end])?;
        let (mut slot, mut ty, mut rest) = (own.slot, own.ty.clone(), &path[end..]);
        while !rest.is_empty() {
            if let Some(inner) = rest.strip_prefix('[') {
                let (index, after) = inner.split_once(']')?;
                let index: u32 = index.parse().ok()?;
                let element = match &ty {
                    Ty::Array(inner, count) if index < *count => (**inner).clone(),
                    _ => return None,
                };
                slot += index * element.slots();
                if after.is_empty() && !matches!(element, Ty::Struct(_)) {
                    let left = ty.length() - index;
                    return Some((slot, Ty::Array(element.into(), left)));
                }
                (ty, rest) = (element, after);
            } else {
                let field = rest.strip_prefix('.')?;
                let end = field.find(['[', '.']).unwrap_or(field.len());
                let Ty::Struct(made) = &ty else {
                    return None;
                };
                let index = made.fields.iter().position(|f| f.0 == field[..end])?;
                slot += made.fields[..index].iter().map(|f| f.1.slots()).sum::<u32>();
                (ty, rest) = (made.fields[index].1.clone(), &field[end..]);
            }
        }
        Some((slot, ty))
    }

    pub fn find_sampler(&self, path: &str) -> Option<usize> {
        let (name, index) = match path.strip_suffix(']').and_then(|p| p.split_once('[')) {
            Some((name, index)) => (name, index.parse::<u32>().ok()?),
            None => (path, 0),
        };
        let own = self.samplers.iter().find(|s| s.name == name && index < s.count)?;
        Some(own.first + index as usize)
    }
}
