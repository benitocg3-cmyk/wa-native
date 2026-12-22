//! Authentication secrets live in the OS credential vault, never preferences.json.
//! The non-secret hint scopes every entry to the exact HTTPS room and pusher.
//! Small bounded chunks accommodate the Windows Credential Manager blob limit.
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
const CHUNK:usize=1024;
const MAX_TOKEN:usize=16384;
const SERVICE:&str="WA Native session";
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
pub struct SessionHint{pub room:String,pub pusher:String,slot:String,chunks:usize}
impl SessionHint{
    fn new(room:&str,pusher:&str,len:usize)->Option<Self>{
        let room=crate::preferences::safe_room(room)?;
        let pusher=crate::network::validated_url(pusher).ok()?.to_string();
        let hint=Self{room,pusher,slot:uuid::Uuid::new_v4().simple().to_string(),chunks:len.div_ceil(CHUNK)};
        hint.valid().then_some(hint)
    }
    pub fn valid(&self)->bool{
        self.room.starts_with("https://")&&crate::preferences::safe_room(&self.room).as_ref()==Some(&self.room)&&
        self.pusher.len()<=2048&&crate::network::validated_url(&self.pusher).is_ok_and(|u|u.scheme()=="https"&&u.query().is_none()&&u.fragment().is_none()&&u.as_str()==self.pusher)&&
        self.slot.len()==32&&self.slot.bytes().all(|b|b.is_ascii_hexdigit())&&(1..=MAX_TOKEN/CHUNK).contains(&self.chunks)
    }
    fn entry(&self,index:usize)->Result<keyring::Entry,String>{
        if !self.valid()||index>=self.chunks{return Err("Session locale invalide.".into());}
        let mut h=Sha256::new();h.update(b"wa-native-session-v1\0");h.update(self.room.as_bytes());h.update(b"\0");h.update(self.pusher.as_bytes());h.update(b"\0");h.update(self.slot.as_bytes());
        keyring::Entry::new(SERVICE,&format!("{:x}-{index}",h.finalize())).map_err(|_|"Coffre d’identifiants indisponible.".into())
    }
    pub fn read(&self)->Result<crate::auth::Identity,String>{
        let mut bytes=zeroize::Zeroizing::new(Vec::new());
        for i in 0..self.chunks{
            let part=zeroize::Zeroizing::new(self.entry(i)?.get_secret().map_err(|_|"Session mémorisée inaccessible. Reconnecte-toi à ton compte.".to_owned())?);
            if part.is_empty()||part.len()>CHUNK||(i+1<self.chunks&&part.len()!=CHUNK){return Err("Session locale invalide.".into());}
            bytes.extend_from_slice(&part);
        }
        let token=std::str::from_utf8(&bytes).map_err(|_|"Session locale invalide.")?.to_owned();
        if token.is_empty()||token.len()>MAX_TOKEN||token.chars().any(char::is_control){return Err("Session locale invalide.".into());}
        Ok(crate::auth::Identity{room:self.room.clone(),pusher:self.pusher.clone(),token})
    }
    pub fn delete(&self)->Result<(),String>{
        let mut failed=false;
        for i in 0..self.chunks{
            match self.entry(i)?.delete_credential(){Ok(())|Err(keyring::Error::NoEntry)=>{},Err(_)=>failed=true}
        }
        if failed{Err("Impossible d’effacer complètement la session dans le coffre. Réessaie.".into())}else{Ok(())}
    }
}
pub fn remember(identity:&crate::auth::Identity,room:&str,pusher:&str)->Result<SessionHint,String>{
    if identity.token.is_empty()||identity.token.len()>MAX_TOKEN||identity.token.chars().any(char::is_control)||identity.pusher!=pusher{return Err("Session non mémorisable.".into());}
    let hint=SessionHint::new(room,pusher,identity.token.len()).ok_or("La connexion mémorisée exige une salle et un pusher HTTPS.")?;
    for (i,chunk) in identity.token.as_bytes().chunks(CHUNK).enumerate(){
        let result=hint.entry(i).and_then(|entry|entry.set_secret(chunk).map_err(|_|"Le coffre système a refusé la mémorisation. Utilise la connexion normale.".to_owned()));
        if let Err(e)=result{let _=hint.delete();return Err(e);}
    }
    Ok(hint)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn hint_has_no_secret_and_requires_https(){
        let hint=SessionHint::new("https://play.example/@/org/world/room","https://pusher.example/",2400).unwrap();
        assert_eq!(hint.chunks,3);assert!(hint.valid());
        assert!(!serde_json::to_string(&hint).unwrap().contains("token"));
        assert!(SessionHint::new("https://play.example/@/org/world/room","http://pusher.example/",100).is_none());
        assert!(SessionHint::new("https://play.example/@/org/world/room?token=secret","https://pusher.example/",100).is_none());
    }
}
