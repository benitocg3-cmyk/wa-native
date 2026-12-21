//! Compact, typed entity properties, retained only for interactive WAM objects.
use crate::{wam,network,map_audio,protocol};
use serde_json::Value;
use url::Url;
#[derive(Clone,Debug)]
pub enum Action{
    Link{label:String,link:String},
    File{label:String,link:String,name:String},
    Audio{label:String,link:String,gain:f32,broadcast:bool,radius:Option<f32>},
}
impl Action{
    pub fn label(&self)->&str{match self{Self::Link{label,..}|Self::Audio{label,..}|Self::File{label,..}=>label}}
}
#[derive(Clone,Debug)]
pub struct Info{pub name:String,pub description:String,pub searchable:bool,pub actions:Vec<Action>}
fn text(p:&Value,key:&str,max:usize)->String{
    p.get(key).and_then(Value::as_str).unwrap_or("").chars().filter(|c|!c.is_control()||*c=='\n').take(max).collect()
}
impl Info{
    pub fn parse(name:Option<String>,properties:Vec<Value>)->Option<Box<Self>>{
        let mut info=Self{name:name.unwrap_or_default().chars().take(128).collect(),description:String::new(),searchable:false,actions:Vec::new()};
        // Bound retained strings per interactive entity. Most entities allocate nothing.
        let mut remaining=4096usize;
        for p in properties.iter().take(64){
            let label=text(p,"buttonLabel",100);
            match p.get("type").and_then(Value::as_str){
                Some("entityDescriptionProperties")=>{info.description=text(p,"description",512);info.searchable=p.get("searchable").and_then(Value::as_bool)==Some(true);}
                Some("openWebsite")|Some("openFile")|Some("playAudio") if info.actions.len()<8=>{
                    let audio=p.get("type").and_then(Value::as_str)==Some("playAudio");
                    let Some(link)=p.get(if audio{"audioLink"}else{"link"}).and_then(Value::as_str).filter(|s|!s.is_empty()&&s.len()<=2048) else{continue};
                    let size=link.len()+label.len();
                    if size>remaining{continue;}remaining-=size;
                    if audio{
                        let gain=p.get("volume").and_then(Value::as_f64).unwrap_or(1.).clamp(0.,1.) as f32;
                        let radius=p.get("audibleRadius").and_then(Value::as_f64).filter(|n|n.is_finite()&&*n>=0.).map(|r|r.min(1_000_000.) as f32);
                        info.actions.push(Action::Audio{label:if label.is_empty(){"Lire le son".into()}else{label},link:link.into(),gain,broadcast:p.get("playForAllUsers").and_then(Value::as_bool)==Some(true),radius});
                    }else if p.get("type").and_then(Value::as_str)==Some("openFile"){
                        info.actions.push(Action::File{label:if label.is_empty(){"Ouvrir le fichier".into()}else{label},link:link.into(),name:text(p,"name",128)});
                    }else{
                        info.actions.push(Action::Link{label:if label.is_empty(){"Ouvrir le site".into()}else{label},link:link.into()});
                    }
                }
                _=>{}
            }
        }
        (!info.actions.is_empty()||!info.description.is_empty()||info.searchable).then(||Box::new(info))
    }
}
pub fn url(base:&str,link:&str)->Option<Url>{
    let base=network::validated_url(base).ok()?;
    let target=network::validated_url(base.join(link).ok()?.as_str()).ok()?;
    if base.scheme()=="https"&&target.scheme()!="https"{return None;}
    Some(target)
}
pub fn near(object:&wam::Object,position:(f32,f32))->bool{
    let (x,y)=position;
    x>=object.x-14.&&x<=object.x+object.size.0+14.&&y>=object.y-14.&&y<=object.y+object.size.1+14.
}
pub fn broadcast(scene:&wam::Scene,map:&str,msg:protocol::EntityMessage,position:(f32,f32))->Option<(map_audio::Spec,Option<map_audio::Spatial>)>{
    let sound=msg.event?.sound?.url;
    let object=scene.objects.iter().find(|o|o.id==msg.id)?;
    if !scene.can_read_object(object){return None;}
    // Never download a URL supplied only by a remote user: require an exact
    // broadcast-enabled sound declared on the currently loaded entity.
    let action=object.interaction.as_ref()?.actions.iter().find(|a|matches!(a,Action::Audio{link,broadcast:true,..} if link==&sound))?;
    let Action::Audio{gain,radius,..}=action else{return None;};
    let spec=map_audio::resolve(map,&sound,f64::from(*gain),false)?;
    let spatial=radius.map(|r|map_audio::Spatial{bounds:(object.x-14.,object.y-14.,object.x+object.size.0+14.,object.y+object.size.1+14.),radius:r});
    if spatial.is_some_and(|s|s.factor(position)<=0.){return None;}
    Some((spec,spatial))
}
#[cfg(test)]
mod tests{
    #[test]fn retains_actions_and_description(){
        let properties=serde_json::from_str(r#"[{"type":"entityDescriptionProperties","description":"Agenda"},{"type":"openWebsite","link":"https://example.org"},{"type":"playAudio","audioLink":"s.ogg","playForAllUsers":true,"audibleRadius":120}]"#).unwrap();
        let data=super::Info::parse(Some("Tableau".into()),properties).unwrap();
        assert_eq!(data.description,"Agenda");assert_eq!(data.actions.len(),2);
        assert!(matches!(&data.actions[1],super::Action::Audio{broadcast:true,..}));
        assert!(super::url("https://example.org/map","file:///etc/passwd").is_none());
    }
}
