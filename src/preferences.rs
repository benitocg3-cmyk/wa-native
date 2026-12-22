//! Local non-secret preferences. Authentication secrets are stored only in the native credential vault.
use serde::{Deserialize,Serialize};
use std::{io::{Read,Write},path::PathBuf};
const MAX_FILE:u64=48*1024;
const MAX_ROOMS:usize=8;
const MAX_PROFILES:usize=8;
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct AvatarPreference{key:String,ids:Vec<String>,#[serde(default)] companion:Option<String>}
impl AvatarPreference{
    fn valid(&self)->bool{
        self.key.len()==64&&self.key.bytes().all(|b|b.is_ascii_hexdigit())&&crate::auth::valid_texture_ids(&self.ids)&&self.companion.as_deref().is_none_or(crate::auth::valid_texture_id)
    }
}
/// Scope the preference to one account and one pusher endpoint (including its
/// deployment prefix), without writing the account identifier itself to disk.
fn avatar_key(pusher:&str,uuid:&str)->Option<String>{
    use sha2::{Digest,Sha256};
    let mut url=crate::network::validated_url(pusher).ok()?;
    if url.query().is_some()||url.fragment().is_some()||uuid.is_empty()||uuid.len()>256||uuid.chars().any(char::is_control){return None;}
    if !url.path().ends_with('/'){let path=format!("{}/",url.path());url.set_path(&path);}
    let mut hash=Sha256::new();
    hash.update(b"wa-native-avatar-v1\0");hash.update(url.as_str().as_bytes());hash.update(b"\0");hash.update(uuid.as_bytes());
    Some(format!("{:x}",hash.finalize()))
}
pub fn cached_avatar(profiles:&[AvatarPreference],pusher:&str,uuid:&str)->Option<Vec<String>>{
    let key=avatar_key(pusher,uuid)?;
    profiles.iter().find(|p|p.key==key&&p.valid()).map(|p|p.ids.clone())
}
pub fn cached_companion(profiles:&[AvatarPreference],pusher:&str,uuid:&str)->Option<String>{
    let key=avatar_key(pusher,uuid)?;
    profiles.iter().find(|p|p.key==key&&p.valid()).and_then(|p|p.companion.clone())
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
pub struct Recent{pub url:String,pub name:String}
/// Independent bounded image resolutions. These are maximums, never upscales.
#[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq,Default)]
pub enum Resolution{P360,P480,P720,#[default]P1080,P1440,P2160}
impl Resolution{
    pub const ALL:[Self;6]=[Self::P360,Self::P480,Self::P720,Self::P1080,Self::P1440,Self::P2160];
    pub fn label(self)->&'static str{match self{Self::P360=>"360p",Self::P480=>"480p",Self::P720=>"720p",Self::P1080=>"1080p",Self::P1440=>"1440p (2K)",Self::P2160=>"2160p (4K)"}}
    pub fn dimensions(self)->(u32,u32){match self{Self::P360=>(640,360),Self::P480=>(640,480),Self::P720=>(1280,720),Self::P1080=>(1920,1080),Self::P1440=>(2560,1440),Self::P2160=>(3840,2160)}}
    pub fn bitrate(self)->u64{match self{Self::P360=>600_000,Self::P480=>900_000,Self::P720=>2_000_000,Self::P1080=>4_000_000,Self::P1440=>7_000_000,Self::P2160=>14_000_000}}
}
/// Transfer curve of the desktop capture, before SDR video encoding. This is
/// independent of camera or received video and defaults to unchanged sRGB.
#[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq,Default)]
pub enum ScreenColors{#[default]Standard,Lighten,LinearSrgb}
impl ScreenColors{
    pub const ALL:[Self;3]=[Self::Standard,Self::Lighten,Self::LinearSrgb];
    pub fn label(self)->&'static str{match self{Self::Standard=>"Standard (sRGB)",Self::Lighten=>"Tons moyens plus clairs",Self::LinearSrgb=>"Source linéaire → sRGB"}}
    pub(crate) fn lookup(self)->[u8;256]{
        std::array::from_fn(|i|{
            let x=i as f64/255.;
            let value=match self{Self::Standard=>x,Self::Lighten=>x.powf(1./1.4),Self::LinearSrgb=>if x<=0.0031308{12.92*x}else{1.055*x.powf(1./2.4)-0.055}};
            (255.*value).round().clamp(0.,255.) as u8
        })
    }
}
#[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq)]
#[serde(default)]
pub struct VideoSettings{pub receive_camera:Resolution,pub receive_screen:Resolution,pub send_camera:Resolution,pub send_screen:Resolution,pub screen_colors:ScreenColors}
impl Default for VideoSettings{
    fn default()->Self{Self{receive_camera:Resolution::P720,receive_screen:Resolution::P1080,send_camera:Resolution::P480,send_screen:Resolution::P1080,screen_colors:ScreenColors::Standard}}
}
#[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq,Default)]
pub enum BubbleSound{#[default]Chime,Soft,Off}
impl BubbleSound{
    pub const ALL:[Self;3]=[Self::Chime,Self::Soft,Self::Off];
    pub fn label(self)->&'static str{match self{Self::Chime=>"Carillon",Self::Soft=>"Doux",Self::Off=>"Désactivé"}}
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(default)]
pub struct Settings{
    pub mic:Option<String>,pub speaker:Option<String>,pub camera:u32,pub auto_listen:bool,pub auto_bubbles:bool,
    pub map_audio:bool,pub map_volume:f32,pub zoom:f32,pub attention:bool,pub invite_sound:bool,pub bubble_sound:BubbleSound,pub notification_volume:f32,pub duplicate_dont_remind:bool,pub video:VideoSettings,
}
impl Default for Settings{fn default()->Self{Self{mic:None,speaker:None,camera:0,auto_listen:false,auto_bubbles:true,map_audio:true,map_volume:1.,zoom:1.,attention:true,invite_sound:true,bubble_sound:BubbleSound::Chime,notification_volume:0.7,duplicate_dont_remind:false,video:VideoSettings::default()}}}
impl Settings{
    fn sanitize(&mut self){
        for name in [&mut self.mic,&mut self.speaker]{if name.as_ref().is_some_and(|s|s.is_empty()||s.len()>512||s.chars().any(char::is_control)){*name=None;}}
        self.camera=self.camera.min(15);
        self.map_volume=if self.map_volume.is_finite(){self.map_volume.clamp(0.,1.)}else{1.};
        self.notification_volume=if self.notification_volume.is_finite(){self.notification_volume.clamp(0.,1.)}else{0.7};
        self.zoom=if self.zoom.is_finite(){self.zoom.clamp(0.5,3.)}else{1.};
    }
}
#[derive(Serialize,Deserialize)]
#[serde(default)]
pub struct Preferences{pub remember:bool,pub rooms:Vec<Recent>,pub name:String,pub avatars:Vec<AvatarPreference>,pub settings:Settings,pub remember_session:bool,pub session:Option<crate::vault::SessionHint>}
impl Default for Preferences{fn default()->Self{Self{remember:true,rooms:vec![],name:String::new(),avatars:vec![],settings:Settings::default(),remember_session:true,session:None}}}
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
        this.avatars.retain(AvatarPreference::valid);this.avatars.truncate(MAX_PROFILES);
        if !this.remember{this.rooms.clear();this.name.clear();this.avatars.clear();}
        this.settings.sanitize();
        if this.session.as_ref().is_some_and(|hint|!hint.valid()){this.session=None;}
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
    pub fn remember_avatar(&mut self,pusher:&str,uuid:&str,ids:&[String],companion:Option<&str>)->Result<(),String>{
        if !self.remember||!crate::auth::valid_texture_ids(ids){return Ok(());}
        let Some(key)=avatar_key(pusher,uuid)else{return Ok(());};
        let companion=companion.filter(|id|crate::auth::valid_texture_id(id)).map(str::to_owned);
        if self.avatars.iter().any(|p|p.key==key&&p.ids.as_slice()==ids&&p.companion==companion){return Ok(());}
        self.avatars.retain(|p|p.key!=key);self.avatars.insert(0,AvatarPreference{key,ids:ids.to_vec(),companion});self.avatars.truncate(MAX_PROFILES);
        self.save()
    }
    pub fn toggle(&mut self,remember:bool)->Result<(),String>{
        self.remember=remember;if !remember{self.rooms.clear();self.name.clear();self.avatars.clear();}
        self.save()
    }
    pub fn forget(&mut self)->Result<(),String>{
        self.rooms.clear();self.name.clear();self.avatars.clear();self.save()
    }
    pub fn save(&self)->Result<(),String>{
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
pub(crate) fn safe_room(value:&str)->Option<String>{
    if value.len()>2048{return None;}
    let u=crate::network::validated_url(value).ok()?;
    // Only canonical WA room routes; skip arbitrary or token-bearing links.
    if u.query().is_some()||u.fragment().is_some()||!u.path_segments()?.any(|p|p=="@"||p=="_"||p=="*"){return None;}
    Some(u.to_string())
}
#[cfg(test)]
mod tests{
    #[test]fn avatar_preference_is_scoped_and_contains_no_raw_account_id(){
        let ids=vec!["private-avatar".to_owned()];
        let p=super::AvatarPreference{key:super::avatar_key("https://a.example/pusher","alice@example.org").unwrap(),ids:ids.clone(),companion:Some("cat1".into())};
        assert!(p.valid());
        assert!(!serde_json::to_string(&p).unwrap().contains("alice@example.org"));
        assert_eq!(super::cached_avatar(std::slice::from_ref(&p),"https://a.example/pusher/","alice@example.org"),Some(ids));
        assert!(super::cached_avatar(std::slice::from_ref(&p),"https://a.example/pusher","bob@example.org").is_none());
        assert!(super::cached_avatar(&[p],"https://b.example/pusher","alice@example.org").is_none());
    }
    #[test]fn older_preferences_migrate_and_settings_roundtrip(){
        let mut p:super::Preferences=serde_json::from_str("{\"remember\":false}").unwrap();
        assert!(!p.remember);assert!(p.remember_session);assert_eq!(p.settings,super::Settings::default());
        p.settings.mic=Some("USB microphone".into());p.settings.camera=3;p.settings.map_volume=0.25;p.settings.auto_listen=true;p.settings.video.receive_screen=super::Resolution::P2160;p.settings.video.send_camera=super::Resolution::P1080;p.settings.video.screen_colors=super::ScreenColors::LinearSrgb;
        let parsed:super::Preferences=serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(parsed.settings,p.settings);
        assert!(super::Preferences::default().remember);
        let old:super::Settings=serde_json::from_str("{\"auto_listen\":false}").unwrap();assert!(old.auto_bubbles);assert!(!old.auto_listen);
    }
    #[test]fn no_identity_or_token_urls_in_history(){
        assert_eq!(super::safe_room("https://play.example.org/@/org/world/room").as_deref(),Some("https://play.example.org/@/org/world/room"));
        for bad in ["https://play.example.org/@/org/world/room?token=abc","https://play.example.org/@/org/world/room#secret","https://user:pass@play.example.org/@/world/room","https://play.example.org/login"]{assert!(super::safe_room(bad).is_none());}
    }
}
