//! Independently specified calendar boundaries for real editorial commands.
use crate::finance_model::{byte,signed,word};
use tor_ads::domain::editorial::{Action,CampaignSpec,Command,valid_command_key};
use tor_contracts::exposure::PromotionSlot;
use serde_json::json;

const DATES: [(&str,Option<i64>);12] = [
    ("1970-01-01T00:00:00Z",Some(0)),
    ("1970-01-01T03:00:00+03:00",Some(0)),
    ("1970-01-01T00:00:01Z",Some(1)),
    ("1970-01-02T00:00:00Z",Some(86400)),
    ("1971-01-01T00:00:00Z",Some(31536000)),
    ("1971-01-02T00:00:00Z",Some(31622400)),
    ("1971-01-02T00:00:01Z",Some(31622401)),
    ("1969-12-31T23:59:59Z",Some(-1)),
    ("1970-01-01T00:00:00.5Z",None),
    ("3000-01-01T00:00:00Z",Some(32503680000)),
    ("3000-01-01T00:00:01Z",Some(32503680001)),
    ("2026-02-30T00:00:00Z",None),
];

fn check(command: &Command, times: Option<(Option<i64>,Option<i64>)>) {
    let shape = if command.action == Action::Create {
        command.campaign_id.is_none() && command.expected_revision == 0
    } else {
        command.campaign_id.is_some_and(|id| id > 0) && command.expected_revision > 0 && command.expected_revision < i64::MAX
    } && matches!(command.action,Action::Create|Action::Update) == command.details.is_some();
    let spec_ok = match (&command.details,times) {
        (None,None)=>true,
        (Some(spec),Some((Some(start),Some(end)))) => spec.book_id>0 && (0..=100).contains(&spec.priority)
            && spec.daily_view_target.is_none_or(|v|v>0 && spec.slot==PromotionSlot::HomePromoStrip)
            && start>=0 && end<=32_503_680_000 && (1..=31_622_400).contains(&(i128::from(end)-i128::from(start))),
        _=>false,
    };
    let actual = command.normalize();
    assert_eq!(actual.is_ok(),shape && spec_ok);
    if let Ok(normalized)=actual {
        let row=serde_json::to_value(normalized).unwrap();
        assert_eq!(row["action"],json!(command.action.as_str()));
        assert_eq!(row["campaign_id"],json!(command.campaign_id));
        assert_eq!(row["expected_revision"],json!(command.expected_revision));
        if let Some(spec)=&command.details {
            let (start,end)=times.unwrap();
            let mut expected=json!({"book_id":spec.book_id,"slot":spec.slot.as_str(),"starts_at":start.unwrap(),"ends_at":end.unwrap(),"priority":spec.priority});
            if let Some(target)=spec.daily_view_target { expected["daily_view_target"]=json!(target); }
            assert_eq!(row["details"],expected);
        } else { assert!(row["details"].is_null()); }
    }
}
pub fn check_editorial_commands(data: &[u8]) {
    let raw=String::from_utf8_lossy(data);
    assert_eq!(valid_command_key(&raw),raw.len()==43 && raw.bytes().all(|b| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_".contains(&b)));
    let actions=[Action::Create,Action::Update,Action::Activate,Action::Pause,Action::End];
    let action=actions[usize::from(byte(data,0)%5)];
    let start=DATES[usize::from(byte(data,1))%DATES.len()];
    let end=DATES[usize::from(byte(data,2))%DATES.len()];
    let spec=CampaignSpec{
        book_id:if byte(data,3)%2==0 {1}else{signed(data,4)},
        slot:PromotionSlot::ALL[usize::from(byte(data,12)%4)],
        starts_at:start.0.into(),ends_at:end.0.into(),
        priority:if byte(data,13)%2==0 {i16::from(byte(data,14)%101)}else{i16::from_le_bytes(word(data,14))},
        daily_view_target:if byte(data,16)%2==0 {None}else{Some(signed(data,17))},
    };
    let details=(byte(data,25)%2==0).then_some(spec.clone());
    let command=Command{action,campaign_id:if byte(data,26)%2==0 {None}else{Some(signed(data,27))},expected_revision:signed(data,35),details};
    let times=command.details.as_ref().map(|_|(start.1,end.1));
    check(&command,times);
    let fixed=CampaignSpec{book_id:1,slot:PromotionSlot::HomePromoStrip,starts_at:start.0.into(),ends_at:end.0.into(),priority:50,daily_view_target:Some(1)};
    check(&Command{action:Action::Create,campaign_id:None,expected_revision:0,details:Some(fixed)},Some((start.1,end.1)));
    for a in actions {
        let details=matches!(a,Action::Create|Action::Update).then_some(CampaignSpec{book_id:1,slot:PromotionSlot::HomeFeatured,starts_at:DATES[1].0.into(),ends_at:DATES[3].0.into(),priority:100,daily_view_target:None});
        let times=details.as_ref().map(|_|(Some(0),Some(86400)));
        check(&Command{action:a,campaign_id:(a!=Action::Create).then_some(1),expected_revision:if a==Action::Create{0}else{1},details},times);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_campaign_controls() {
        for start in 0..DATES.len() {
            for end in 0..DATES.len() {
                let mut data=[0;45];data[1]=start as u8;data[2]=end as u8;
                check_editorial_commands(&data);
            }
        }
    }
}
