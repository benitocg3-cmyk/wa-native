//! Matrix event relations. Edits are applied only for the original sender;
//! redactions and reactions retain their event identities for correct removal.
use crate::matrix::Line;
use serde_json::{Value,json};
use std::collections::{BTreeMap,BTreeSet,VecDeque};

pub enum Event{Line(Line),Relation(Relation)}
#[derive(Clone)]
pub enum Relation{
    Edit{id:String,target:String,sender:String,text:String,timestamp:u64},
    Reaction{id:String,target:String,sender:String,key:String},
    Redact{target:String},
}
pub fn valid_id(s:&str)->bool{s.starts_with('$')&&s.len()>1&&s.len()<=512&&!s.chars().any(|c|c.is_control()||c.is_whitespace())}
fn id(v:&Value,key:&str)->Option<String>{v.get(key)?.as_str().filter(|s|valid_id(s)).map(str::to_owned)}
pub fn valid_session(s:&str)->bool{!s.is_empty()&&s.len()<=256&&s.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'+'|b'/'|b'='|b'-'|b'_'))}
pub fn body(value:&Value)->Option<String>{value.get("body")?.as_str().map(|s|s.chars().take(4000).collect())}
pub fn strip_fallback(text:&str)->String{
    if text.starts_with("> "){if let Some((quote,body))=text.split_once("\n\n"){if quote.lines().all(|l|l.starts_with("> ")){return body.to_owned();}}}
    text.to_owned()
}
pub fn parse(v:&Value)->Option<Event>{
    let kind=v.get("type")?.as_str()?;
    let idv=id(v,"event_id")?;
    let sender=v.get("sender")?.as_str()?.chars().take(200).collect::<String>();
    let timestamp=v.get("origin_server_ts").and_then(Value::as_u64).unwrap_or_default();
    let content=v.get("content")?;
    if v.pointer("/unsigned/redacted_because").is_some(){
        return Some(Event::Relation(Relation::Redact{target:idv}));
    }
    let relation=content.get("m.relates_to");
    if kind=="m.room.redaction"{
        return Some(Event::Relation(Relation::Redact{target:id(content,"redacts").or_else(||id(v,"redacts"))?}));
    }
    if kind=="m.reaction"{
        let r=relation?;
        if r.get("rel_type")?.as_str()?!="m.annotation"{return None;}
        let key=r.get("key")?.as_str().filter(|s|!s.is_empty()&&s.len()<=64&&!s.chars().any(char::is_control))?.into();
        return Some(Event::Relation(Relation::Reaction{id:idv,target:id(r,"event_id")?,sender,key}));
    }
    if kind=="m.room.message"&&relation.and_then(|r|r.get("rel_type")).and_then(Value::as_str)==Some("m.replace"){
        let r=relation?;let edited=content.get("m.new_content")?;
        if edited.get("msgtype").and_then(Value::as_str)!=Some("m.text"){return None;}
        let text=body(edited)?;
        return Some(Event::Relation(Relation::Edit{id:idv,target:id(r,"event_id")?,sender,text,timestamp}));
    }
    let text=match kind{"m.room.message"=>body(content)?,"m.room.encrypted"=>"[Message chiffré : clé de cette session indisponible]".into(),_=>return None};
    let reply=relation.and_then(|r|r.get("m.in_reply_to")).and_then(|r|id(r,"event_id"));
    let text=if reply.is_some(){strip_fallback(&text)}else{text};
    let attachment=if kind=="m.room.message"{crate::matrix_media::Attachment::from_content(content)}else{None};
    let editable=kind=="m.room.message"&&content.get("msgtype").and_then(Value::as_str)==Some("m.text");
    let session=if kind=="m.room.encrypted"&&content.get("algorithm").and_then(Value::as_str)==Some("m.megolm.v1.aes-sha2"){
        content.get("session_id").and_then(Value::as_str).filter(|s|valid_session(s)).map(str::to_owned)
    }else{None};
    Some(Event::Line(Line{id:idv,sender,text,timestamp,attachment,reply,editable,encrypted:kind=="m.room.encrypted",redacted:false,session}))
}
impl Relation{
    fn id(&self)->Option<&str>{match self{Self::Edit{id,..}|Self::Reaction{id,..}=>Some(id),_=>None}}
    fn cost(&self)->usize{match self{Self::Edit{id,target,sender,text,..}=>id.len()+target.len()+sender.len()+text.len()+128,Self::Reaction{id,target,sender,key}=>id.len()+target.len()+sender.len()+key.len()+128,Self::Redact{target}=>target.len()+64}}
}
#[derive(Default)]
pub struct Relations{events:VecDeque<Relation>,redactions:BTreeSet<String>,bytes:usize}
impl Relations{
    pub fn insert(&mut self,relation:Relation){
        if let Relation::Redact{target}=&relation{
            if !self.redactions.insert(target.clone()){return;}
        }else if relation.id().is_some_and(|id|self.events.iter().any(|r|r.id()==Some(id))){return;}
        self.bytes+=relation.cost();self.events.push_back(relation);
        while self.events.len()>384||self.bytes>96*1024{
            if let Some(old)=self.events.pop_front(){
                self.bytes=self.bytes.saturating_sub(old.cost());
                if let Relation::Redact{target}=old{self.redactions.remove(&target);}
            }else{break;}
        }
    }
    pub fn is_redacted(&self,id:&str)->bool{self.redactions.contains(id)}
    pub fn text<'a>(&'a self,line:&'a Line)->(&'a str,bool){
        if line.redacted||self.is_redacted(&line.id){return ("Message supprimé",false);}
        if !line.editable{return (&line.text,false);}
        let edit=self.events.iter().filter_map(|r|match r{
            Relation::Edit{id,target,sender,text,timestamp} if target==&line.id&&sender==&line.sender&&!self.is_redacted(id)=>Some((*timestamp,id.as_str(),text.as_str())),_=>None,
        }).max_by(|a,b|(a.0,a.1).cmp(&(b.0,b.1)));
        edit.map(|(_,_,text)|(text,true)).unwrap_or((&line.text,false))
    }
    pub fn reactions(&self,line:&Line,own:&str)->BTreeMap<String,(usize,Option<String>)>{
        let mut users:BTreeMap<String,BTreeSet<&str>>=BTreeMap::new();let mut result=BTreeMap::new();
        if line.redacted||self.is_redacted(&line.id){return result;}
        for r in &self.events{
            if let Relation::Reaction{id,target,sender,key}=r{
                if target!=&line.id||self.is_redacted(id){continue;}
                if users.len()>=32&&!users.contains_key(key){continue;}
                let senders=users.entry(key.clone()).or_default();
                if senders.insert(sender.as_str()){
                    let item=result.entry(key.clone()).or_insert((0,None));item.0+=1;
                    if sender==own{item.1=Some(id.clone());}
                }
            }
        }
        result
    }
}
#[derive(Clone)]
pub enum Compose{Reply{target:String,sender:String,excerpt:String},Edit{target:String}}
impl Compose{
    pub fn target(&self)->&str{match self{Self::Reply{target,..}|Self::Edit{target}=>target}}
    pub fn label(&self)->String{match self{Self::Reply{sender,excerpt,..}=>format!("Réponse à {sender} · {excerpt}"),Self::Edit{..}=>"Modifier le message".into()}}
}
pub fn message(text:&str,compose:Option<&Compose>)->Value{
    match compose{
        Some(Compose::Reply{target,sender,excerpt})=>{
            let sender=sender.replace(['\n','\r','>','<'],"");
            let quoted=excerpt.lines().map(|line|format!("> {line}")).collect::<Vec<_>>().join("\n");
            let body=format!("> <{sender}> {}\n\n{text}",quoted.strip_prefix("> ").unwrap_or(&quoted));
            json!({"msgtype":"m.text","body":body,"m.relates_to":{"m.in_reply_to":{"event_id":target}}})
        }
        Some(Compose::Edit{target})=>json!({"msgtype":"m.text","body":format!("* {text}"),"m.new_content":{"msgtype":"m.text","body":text},"m.relates_to":{"rel_type":"m.replace","event_id":target}}),
        None=>json!({"msgtype":"m.text","body":text}),
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn edit_author_and_redaction(){
        let Some(Event::Line(line))=parse(&json!({"type":"m.room.message","event_id":"$a","sender":"@a:x","content":{"msgtype":"m.text","body":"Original"}}))else{panic!()};
        let mut relations=Relations::default();
        for (id,sender,text) in [("$bad","@b:x","spoof"),("$good","@a:x","edited")]{
            let Some(Event::Relation(r))=parse(&json!({"type":"m.room.message","event_id":id,"sender":sender,"content":{"msgtype":"m.text","body":"* edit","m.new_content":{"msgtype":"m.text","body":text},"m.relates_to":{"rel_type":"m.replace","event_id":"$a"}}}))else{panic!()};
            relations.insert(r);
        }
        assert_eq!(relations.text(&line),("edited",true));relations.insert(Relation::Redact{target:"$good".into()});
        assert_eq!(relations.text(&line),("Original",false));
        assert_eq!(strip_fallback("> <@a:x> hello\n> world\n\nreply"),"reply");
    }
}
