//! Native, server-backed discussion activities. No local optimistic votes or
//! copies of the shared state outside the bounded working set in meeting.rs.
use eframe::egui;
use prost::Message;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap,BTreeSet};
use crate::meeting::Action;

#[derive(Clone,PartialEq,Message)]
pub struct CreatePoll{
    #[prost(string,tag="1")]pub question:String,
    #[prost(string,tag="2")]pub kind:String,
    #[prost(string,repeated,tag="3")]pub answers:Vec<String>,
    #[prost(int32,tag="4")]pub max_selections:i32,
}
#[derive(Clone,PartialEq,Message)]
pub struct VotePoll{
    #[prost(string,tag="1")]pub poll_id:String,
    #[prost(string,repeated,tag="2")]pub answer_ids:Vec<String>,
}
#[derive(Clone,PartialEq,Message)]
pub struct ClosePoll{
    #[prost(string,tag="1")]pub poll_id:String,
    #[prost(string,optional,tag="2")]pub closing_message:Option<String>,
}
#[derive(Clone,PartialEq,Message)]
pub struct Id{#[prost(string,tag="1")]pub id:String}
#[derive(Clone,PartialEq,Message)]
pub struct Ask{#[prost(string,tag="1")]pub body:String}
#[derive(Clone,PartialEq,Message)]
pub struct Upvote{#[prost(string,tag="1")]pub question_id:String,#[prost(bool,tag="2")]pub upvoted:bool}

fn length(value:&str,max:usize)->bool{!value.trim().is_empty()&&value.encode_utf16().count()<=max}
fn id(value:&str)->bool{!value.is_empty()&&value.len()<=400&&value.encode_utf16().count()<=100}
pub fn valid_create(p:&CreatePoll)->bool{
    length(&p.question,340)&&matches!(p.kind.as_str(),"open"|"closed")&&(2..=20).contains(&p.answers.len())
        &&p.answers.iter().all(|a|length(a,240))&&p.max_selections>=1&&p.max_selections as usize<=p.answers.len()
}
pub fn valid_action(a:&Action)->bool{match a{
    Action::CreatePoll(p)=>valid_create(p),
    Action::VotePoll(p)=>id(&p.poll_id)&&p.answer_ids.len()<=20&&p.answer_ids.iter().all(|a|id(a))&&p.answer_ids.iter().collect::<BTreeSet<_>>().len()==p.answer_ids.len(),
    Action::ClosePoll(p)=>id(&p.poll_id)&&p.closing_message.as_ref().is_none_or(|m|m.encode_utf16().count()<=500),
    Action::DeletePoll(p)|Action::AnswerQuestion(p)|Action::DeleteQuestion(p)=>id(&p.id),
    Action::AskQuestion(q)=>length(&q.body,500),
    Action::UpvoteQuestion(q)=>id(&q.question_id),
    _=>true,
}}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct Poll{
    id:String,question:String,kind:String,answers:Vec<Answer>,max_selections:usize,sender_id:String,
    sender_name:Option<String>,created_at:u64,end:Option<End>,votes:BTreeMap<String,Vote>,
}
#[derive(Deserialize)]
struct Answer{id:String,text:String}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct Vote{answer_ids:Vec<String>}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct End{closing_message:Option<String>}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct Question{id:String,body:String,sender_id:String,sender_name:Option<String>,created_at:u64,answer:Option<Value>,upvotes:BTreeMap<String,u64>}
#[derive(Deserialize)]
struct Snapshot{polls:BTreeMap<String,Poll>,questions:BTreeMap<String,Question>}
impl Snapshot{
    fn parse(value:&Value)->Option<Self>{
        let s=serde_json::from_value::<Self>(value.clone()).ok()?;
        if s.polls.len()>128||s.questions.len()>256{return None;}
        if s.polls.iter().any(|(key,p)|key!=&p.id||!id(key)||!length(&p.question,340)||!matches!(p.kind.as_str(),"open"|"closed")||!(2..=20).contains(&p.answers.len())
            ||p.max_selections<1||p.max_selections>p.answers.len()||p.sender_id.is_empty()||p.sender_id.len()>512||p.sender_name.as_ref().is_some_and(|s|s.len()>1024)
            ||p.answers.iter().any(|a|!id(&a.id)||!length(&a.text,240))||p.answers.iter().map(|a|&a.id).collect::<BTreeSet<_>>().len()!=p.answers.len()
            ||p.votes.len()>2048||p.votes.iter().any(|(v,selection)|v.is_empty()||v.len()>512||selection.answer_ids.len()>p.max_selections||selection.answer_ids.iter().any(|a|!p.answers.iter().any(|x|&x.id==a)))
            ||p.end.as_ref().and_then(|e|e.closing_message.as_ref()).is_some_and(|m|m.encode_utf16().count()>500)){return None;}
        if s.questions.iter().any(|(key,q)|key!=&q.id||!id(key)||!length(&q.body,500)||q.sender_id.is_empty()||q.sender_id.len()>512||q.sender_name.as_ref().is_some_and(|s|s.len()>1024)||q.upvotes.len()>2048||q.upvotes.keys().any(|k|k.is_empty()||k.len()>512)){return None;}
        Some(s)
    }
}
pub fn valid_snapshot(value:&Value)->bool{Snapshot::parse(value).is_some()}
#[derive(PartialEq,Eq,Clone,Copy)]
pub enum Completed{Poll,Question,Vote,Other,Hand}
#[derive(Default)]
pub struct Ui{
    pub visible:bool,pub room:Option<String>,tab:u8,poll:Option<String>,selection:BTreeSet<String>,
    new_question:String,question:String,answers:Vec<String>,kind_closed:bool,max_selections:usize,
    create:bool,answered:bool,delete_poll:Option<String>,delete_question:Option<String>,closing:String,
}
impl Ui{
    pub fn room_changed(&mut self,room:Option<String>){
        if self.room!=room{*self=Self{visible:self.visible,room,..Default::default()};}
    }
    pub fn complete(&mut self,kind:Completed,ok:bool){
        if !ok{return;}
        match kind{
            Completed::Poll=>{self.create=false;self.question.clear();self.answers.clear();self.max_selections=1;}
            Completed::Question=>self.new_question.clear(),
            Completed::Vote=>{self.poll=None;self.selection.clear();}
            Completed::Hand=>{},
            Completed::Other=>{self.delete_poll=None;self.delete_question=None;self.closing.clear();}
        }
    }
    pub fn contents(&mut self,ui:&mut egui::Ui,data:&Value,voter:Option<&str>,admin:bool,speaker:bool)->Option<(Action,Completed)>{
        let Some(snapshot)=Snapshot::parse(data)else{ui.weak("État des activités indisponible.");return None;};
        ui.horizontal(|ui|{
            ui.selectable_value(&mut self.tab,0,format!("Sondages · {}",snapshot.polls.len()));
            ui.selectable_value(&mut self.tab,1,format!("Questions · {}",snapshot.questions.len()));
        });
        ui.separator();
        if self.tab==0{self.polls(ui,&snapshot,voter)}else{self.questions(ui,&snapshot,voter,admin,speaker)}
    }
    fn polls(&mut self,ui:&mut egui::Ui,snapshot:&Snapshot,voter:Option<&str>)->Option<(Action,Completed)>{
        let mut action=None;
        if ui.button(if self.create{"Fermer le formulaire"}else{"Créer un sondage"}).clicked(){self.create=!self.create;}
        if self.create{
            if self.answers.len()<2{self.answers=vec![String::new(),String::new()];self.max_selections=1;}
            ui.label("Question");ui.add(egui::TextEdit::multiline(&mut self.question).desired_rows(2).char_limit(340).desired_width(f32::INFINITY));
            let mut remove=None;
            for (i,answer) in self.answers.iter_mut().enumerate(){
                ui.push_id(i,|ui|{ui.horizontal(|ui|{
                    ui.add(egui::TextEdit::singleline(answer).char_limit(240).hint_text(format!("Réponse {}",i+1)).desired_width((ui.available_width()-42.).max(60.)));
                    if ui.small_button("−").clicked(){remove=Some(i);}
                });});
            }
            if self.answers.len()>2{if let Some(i)=remove{self.answers.remove(i);}}
            if self.answers.len()<20&&ui.button("Ajouter une réponse").clicked(){self.answers.push(String::new());}
            self.max_selections=self.max_selections.clamp(1,self.answers.len());
            ui.horizontal(|ui|{
                ui.label("Choix autorisés");ui.add(egui::DragValue::new(&mut self.max_selections).range(1..=self.answers.len()));
            });
            ui.checkbox(&mut self.kind_closed,"Résultats masqués jusqu’à la clôture");
            let poll=CreatePoll{question:self.question.trim().into(),kind:if self.kind_closed{"closed"}else{"open"}.into(),answers:self.answers.iter().map(|a|a.trim().to_owned()).collect(),max_selections:self.max_selections as i32};
            if ui.add_enabled(valid_create(&poll),egui::Button::new("Publier le sondage")).clicked(){action=Some((Action::CreatePoll(poll),Completed::Poll));}
            ui.separator();
        }
        let mut polls:Vec<_>=snapshot.polls.values().collect();polls.sort_by_key(|p|std::cmp::Reverse(p.created_at));
        if polls.is_empty(){ui.weak("Aucun sondage dans cette conversation.");}
        if self.poll.as_ref().is_some_and(|id|!snapshot.polls.contains_key(id)){self.poll=None;self.selection.clear();}
        for poll in polls{
            let mine=voter==Some(poll.sender_id.as_str());
            let vote=voter.and_then(|id|poll.votes.get(id)).map(|v|v.answer_ids.as_slice()).unwrap_or_default();
            let ended=poll.end.is_some();
            let results=ended||(poll.kind=="open"&&!vote.is_empty());
            ui.push_id(&poll.id,|ui|{ui.group(|ui|{
                ui.strong(&poll.question);
                if let Some(name)=&poll.sender_name{ui.small(name);}
                ui.small(if ended{"Clôturé"}else if poll.kind=="closed"{"Résultats masqués"}else{"Sondage ouvert"});
                let selected=self.poll.as_ref()==Some(&poll.id);
                if !ended&&ui.button(if selected{"Annuler la sélection"}else if vote.is_empty(){"Voter"}else{"Modifier mon vote"}).clicked(){
                    if selected{self.poll=None;self.selection.clear();}
                    else{self.poll=Some(poll.id.clone());self.selection=vote.iter().cloned().collect();self.closing.clear();}
                }
                let selected=self.poll.as_ref()==Some(&poll.id);
                let total=poll.votes.values().filter(|v|!v.answer_ids.is_empty()).count();
                for answer in &poll.answers{
                    if selected&&!ended{
                        let mut checked=self.selection.contains(&answer.id);
                        let enabled=checked||poll.max_selections==1||self.selection.len()<poll.max_selections;
                        if ui.add_enabled(enabled,egui::Checkbox::new(&mut checked,&answer.text)).changed(){
                            if checked{if poll.max_selections==1{self.selection.clear();}self.selection.insert(answer.id.clone());}
                            else{self.selection.remove(&answer.id);}
                        }
                    }else{ui.label(if vote.contains(&answer.id){format!("✓ {}",answer.text)}else{answer.text.clone()});}
                    if results{
                        let count=poll.votes.values().filter(|v|v.answer_ids.contains(&answer.id)).count();
                        let pct=if total>0{count as f32/total as f32}else{0.};
                        ui.add(egui::ProgressBar::new(pct).text(format!("{count} · {:.0} %",pct*100.)));
                    }
                }
                if selected&&!ended{
                    let ids=self.selection.iter().filter(|id|poll.answers.iter().any(|a|&a.id==*id)).cloned().collect::<Vec<_>>();
                    ui.horizontal_wrapped(|ui|{
                        if ui.add_enabled(voter.is_some()&&!ids.is_empty()&&ids.len()<=poll.max_selections,egui::Button::new("Confirmer")).clicked(){
                            action=Some((Action::VotePoll(VotePoll{poll_id:poll.id.clone(),answer_ids:ids}),Completed::Vote));
                        }
                        if !vote.is_empty()&&ui.button("Retirer mon vote").clicked(){
                            action=Some((Action::VotePoll(VotePoll{poll_id:poll.id.clone(),answer_ids:vec![]}),Completed::Vote));
                        }
                    });
                }
                if results{ui.small(format!("{total} votant(s)"));}
                if let Some(message)=poll.end.as_ref().and_then(|e|e.closing_message.as_ref()){ui.label(message);}
                if mine{
                    if !ended{
                        egui::CollapsingHeader::new("Clôturer").show(ui,|ui|{
                            // Separate per-poll id; the draft is only used for the selected target.
                            if self.poll.as_ref()!=Some(&poll.id)&&ui.button("Sélectionner ce sondage").clicked(){self.poll=Some(poll.id.clone());self.selection=vote.iter().cloned().collect();self.closing.clear();}
                            if self.poll.as_ref()==Some(&poll.id){
                                ui.add(egui::TextEdit::multiline(&mut self.closing).hint_text("Message final (optionnel)").char_limit(500).desired_rows(2));
                                if ui.button("Clôturer définitivement").clicked(){action=Some((Action::ClosePoll(ClosePoll{poll_id:poll.id.clone(),closing_message:(!self.closing.trim().is_empty()).then(||self.closing.trim().to_owned())}),Completed::Other));}
                            }
                        });
                    }
                    if self.delete_poll.as_ref()==Some(&poll.id){
                        ui.horizontal(|ui|{
                            if ui.button("Confirmer la suppression").clicked(){action=Some((Action::DeletePoll(Id{id:poll.id.clone()}),Completed::Other));}
                            if ui.button("Annuler").clicked(){self.delete_poll=None;}
                        });
                    }else if ui.small_button("Supprimer").clicked(){self.delete_poll=Some(poll.id.clone());}
                }
            });});
        }
        action
    }
    fn questions(&mut self,ui:&mut egui::Ui,snapshot:&Snapshot,voter:Option<&str>,admin:bool,speaker:bool)->Option<(Action,Completed)>{
        let mut action=None;
        ui.label("Poser une question");
        ui.add(egui::TextEdit::multiline(&mut self.new_question).hint_text("Ta question…").char_limit(500).desired_rows(3).desired_width(f32::INFINITY));
        if ui.add_enabled(length(&self.new_question,500),egui::Button::new("Envoyer la question")).clicked(){
            action=Some((Action::AskQuestion(Ask{body:self.new_question.trim().to_owned()}),Completed::Question));
        }
        let answered=snapshot.questions.values().filter(|q|q.answer.is_some()).count();
        ui.horizontal(|ui|{
            ui.selectable_value(&mut self.answered,false,format!("À répondre · {}",snapshot.questions.len()-answered));
            ui.selectable_value(&mut self.answered,true,format!("Répondues · {answered}"));
        });
        let mut questions=snapshot.questions.values().filter(|q|q.answer.is_some()==self.answered).collect::<Vec<_>>();
        questions.sort_by_key(|q|(std::cmp::Reverse(q.upvotes.len()),q.created_at));
        if questions.is_empty(){ui.weak("Aucune question ici.");}
        for q in questions{
            let own=voter==Some(q.sender_id.as_str());
            let upvoted=voter.is_some_and(|id|q.upvotes.contains_key(id));
            ui.push_id(&q.id,|ui|{ui.group(|ui|{
                ui.label(&q.body);if let Some(name)=&q.sender_name{ui.small(name);}
                ui.horizontal_wrapped(|ui|{
                    if ui.add_enabled(voter.is_some()&&!own&&q.answer.is_none(),egui::Button::new(format!("Soutenir · {}",q.upvotes.len())).selected(upvoted)).clicked(){
                        action=Some((Action::UpvoteQuestion(Upvote{question_id:q.id.clone(),upvoted:!upvoted}),Completed::Other));
                    }
                    if (admin||speaker)&&q.answer.is_none()&&ui.button("Marquer comme répondue").clicked(){action=Some((Action::AnswerQuestion(Id{id:q.id.clone()}),Completed::Other));}
                    if own||admin{
                        if self.delete_question.as_ref()==Some(&q.id){
                            if ui.button("Confirmer la suppression").clicked(){action=Some((Action::DeleteQuestion(Id{id:q.id.clone()}),Completed::Other));}
                            if ui.small_button("Annuler").clicked(){self.delete_question=None;}
                        }else if ui.small_button("Supprimer").clicked(){self.delete_question=Some(q.id.clone());}
                    }
                });
            });});
        }
        action
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn validates_utf16_and_vote_selection(){
        let mut p=CreatePoll{question:"Test".into(),kind:"open".into(),answers:vec!["A".into(),"B".into()],max_selections:1};
        assert!(valid_create(&p));p.max_selections=3;assert!(!valid_create(&p));p.max_selections=1;p.question="😀".repeat(171);assert!(!valid_create(&p));
        assert!(!valid_action(&Action::VotePoll(VotePoll{poll_id:"p".into(),answer_ids:vec!["a".into(),"a".into()]})));
    }
    #[test]fn rejects_inconsistent_snapshot(){
        let mut v=serde_json::json!({"polls":{"p":{"id":"p","question":"Test","kind":"open","answers":[{"id":"a","text":"A"},{"id":"b","text":"B"}],"maxSelections":1,"senderId":"me","createdAt":0,"votes":{}}},"questions":{}});
        assert!(valid_snapshot(&v));v["polls"]["p"]["votes"]["other"]=serde_json::json!({"answerIds":["unknown"]});assert!(!valid_snapshot(&v));
    }
}
