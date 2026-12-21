//! Optional local room history. Never serializes authentication, Matrix data,
//! presence, query strings, media settings, or other session secrets.
use serde::{Deserialize,Serialize};
use std::{io::{Read,Write},path::PathBuf};
const MAX_FILE:u64=16*1024;
const MAX_ROOMS:usize=8;
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
pub struct Recent{pub url:String,pub name:String}
#[derive(Default,Serialize,Deserialize)]
#[serde(default)]
pub struct Preferences{pub remember:bool,pub rooms:Vec<Recent>,pub name:String}
impl Preferences{
    pub fn load()->Self{
        let Some(path)=path()else{return Self::default();};
        let Ok(file)=std::fs::File::open(path)else{return Self::default();};
        let mut bytes=Vec::new();
        if file.take(MAX_FILE+1).read_to_end(&mut bytes).is_err()||bytes.len() as u64>MAX_FILE{return Self::default();}
        let Ok(mut this)=serde_json::from_slice::<Self>(&bytes)else{return Self::default();};
        this.rooms.retain(|r|safe_room(&r.url).as_ref()==Some(&r.url));
        this.rooms.truncate(MAX_ROOMS);
        for r in &mut this.rooms{r.name=r.name.chars().take(100).collect();}
        this.name=this.name.chars().take(24).collect();
        if !this.remember{this.rooms.clear();this.name.clear();}
        this
    }
    pub fn joined(&mut self,room:&str,title:&str,name:&str)->Result<(),String>{
        if !self.remember{return Ok(());}
        if let Some(url)=safe_room(room){
            self.rooms.retain(|r|r.url!=url);
            self.rooms.insert(0,Recent{url,name:title.chars().take(100).collect()});
            self.rooms.truncate(MAX_ROOMS);
        }
        self.name=name.chars().take(24).collect();
        self.save()
    }
    pub fn toggle(&mut self,remember:bool)->Result<(),String>{
        self.remember=remember;if !remember{self.rooms.clear();self.name.clear();}
        self.save()
    }
    pub fn forget(&mut self)->Result<(),String>{
        self.rooms.clear();self.name.clear();self.save()
    }
    fn save(&self)->Result<(),String>{
        let path=path().ok_or("Dossier de préférences indisponible.")?;
        let parent=path.parent().ok_or("Dossier de préférences invalide.")?;
        std::fs::create_dir_all(parent).map_err(|_|"Impossible de créer les préférences locales.")?;
        let bytes=serde_json::to_vec(self).map_err(|_|"Préférences locales invalides.")?;
        if bytes.len() as u64>MAX_FILE{return Err("Préférences trop volumineuses.".into());}
        let temp=parent.join(format!("preferences-{}.tmp",uuid::Uuid::new_v4()));
        let mut options=std::fs::OpenOptions::new();options.create_new(true).write(true);
        #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}
        let result=(||->std::io::Result<()>{
            let mut file=options.open(&temp)?;file.write_all(&bytes)?;file.sync_all()?;drop(file);std::fs::rename(&temp,&path)
        })();
        if result.is_err(){let _=std::fs::remove_file(temp);return Err("Écriture des préférences locales impossible.".into());}
        Ok(())
    }
}
fn path()->Option<PathBuf>{
    #[cfg(target_os="windows")]
    let root=std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os="macos")]
    let root=std::env::var_os("HOME").map(PathBuf::from).map(|p|p.join("Library").join("Application Support"));
    #[cfg(not(any(target_os="windows",target_os="macos")))]
    let root=std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p|p.is_absolute()).or_else(||std::env::var_os("HOME").map(PathBuf::from).map(|p|p.join(".config")));
    Some(root?.join("wa-native").join("preferences.json"))
}
fn safe_room(value:&str)->Option<String>{
    if value.len()>2048{return None;}
    let u=crate::network::validated_url(value).ok()?;
    // Only canonical WA room routes; skip arbitrary or token-bearing links.
    if u.query().is_some()||u.fragment().is_some()||!u.path_segments()?.any(|p|p=="@"||p=="_"||p=="*"){return None;}
    Some(u.to_string())
}
#[cfg(test)]
mod tests{
    #[test]fn no_identity_or_token_urls_in_history(){
        assert_eq!(super::safe_room("https://play.example.org/@/org/world/room").as_deref(),Some("https://play.example.org/@/org/world/room"));
        for bad in ["https://play.example.org/@/org/world/room?token=abc","https://play.example.org/@/org/world/room#secret","https://user:pass@play.example.org/@/world/room","https://play.example.org/login"]{assert!(super::safe_room(bad).is_none());}
    }
}
