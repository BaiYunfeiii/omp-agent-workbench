use std::collections::HashSet;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VerificationBasis {
    pub integration: String,
    pub environment: String,
    pub deployment: String,
    pub assets: String,
    pub suite: String,
    pub decision_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    pub integration: String,
    pub environment: String,
    pub deployment: String,
    pub assets: String,
    pub suite: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Pass,
    Defect,
    Inconclusive,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaseObservation {
    pub id: String,
    pub target: Observation,
    pub verdict: Verdict,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VerificationReport {
    pub before: Option<Observation>,
    pub after: Option<Observation>,
    #[serde(default)]
    pub cases: Vec<CaseObservation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", tag = "status", content = "reason")]
pub enum Assessment {
    Verified,
    ActionableFailure,
    Stale(StaleReason),
    Incomplete(IncompleteReason),
    Rejected(RejectionReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StaleReason {
    BasisChanged,
    TargetMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IncompleteReason {
    MissingVersion,
    MissingObservation,
    NoCases,
    InvalidCaseId,
    InconclusiveCase,
    OwnerFinished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RejectionReason {
    UnassignedReporter,
    NoIndependentVerifier,
}

impl Observation {
    fn compare(&self, basis: &VerificationBasis) -> Option<Assessment> {
        let observed = [
            &self.integration,
            &self.environment,
            &self.deployment,
            &self.assets,
            &self.suite,
        ];
        if observed.iter().any(|value| value.trim().is_empty()) {
            return Some(Assessment::Incomplete(IncompleteReason::MissingVersion));
        }
        let expected = [
            &basis.integration,
            &basis.environment,
            &basis.deployment,
            &basis.assets,
            &basis.suite,
        ];
        (observed != expected).then_some(Assessment::Stale(StaleReason::TargetMismatch))
    }
}

/// The caller supplies the current persisted basis and authenticated run ID.
/// Reported versions must come from probes tied to the actual tested environment.
pub fn assess(
    pinned: &VerificationBasis,
    current: &VerificationBasis,
    implementation_run: &str,
    assigned_verifier: &str,
    authenticated_reporter: &str,
    report: &VerificationReport,
) -> Assessment {
    if assigned_verifier.trim().is_empty() || authenticated_reporter != assigned_verifier {
        return Assessment::Rejected(RejectionReason::UnassignedReporter);
    }
    if implementation_run.trim().is_empty() || implementation_run == assigned_verifier {
        return Assessment::Rejected(RejectionReason::NoIndependentVerifier);
    }
    if pinned != current {
        return Assessment::Stale(StaleReason::BasisChanged);
    }
    if [
        &pinned.integration,
        &pinned.environment,
        &pinned.deployment,
        &pinned.assets,
        &pinned.suite,
    ]
    .iter()
    .any(|value| value.trim().is_empty())
    {
        return Assessment::Incomplete(IncompleteReason::MissingVersion);
    }
    let (Some(before), Some(after)) = (&report.before, &report.after) else {
        return Assessment::Incomplete(IncompleteReason::MissingObservation);
    };
    if let Some(issue) = before.compare(pinned).or_else(|| after.compare(pinned)) {
        return issue;
    }
    if report.cases.is_empty() {
        return Assessment::Incomplete(IncompleteReason::NoCases);
    }

    let mut case_ids = HashSet::with_capacity(report.cases.len());
    let mut inconclusive = false;
    let mut defect = false;
    for case in &report.cases {
        if case.id.trim().is_empty() || !case_ids.insert(case.id.as_str()) {
            return Assessment::Incomplete(IncompleteReason::InvalidCaseId);
        }
        if let Some(issue) = case.target.compare(pinned) {
            return issue;
        }
        match case.verdict {
            Verdict::Pass => (),
            Verdict::Inconclusive => inconclusive = true,
            Verdict::Defect => defect = true,
        }
    }
    if defect {
        Assessment::ActionableFailure
    } else if inconclusive {
        Assessment::Incomplete(IncompleteReason::InconclusiveCase)
    } else {
        Assessment::Verified
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basis() -> VerificationBasis {
        VerificationBasis {
            integration: "wallet-feature-1".into(),
            environment: "local-isolated".into(),
            deployment: "wallet-service-1".into(),
            assets: "wallet-ui-1".into(),
            suite: "wallet-ac06-1".into(),
            decision_revision: 1,
        }
    }

    fn report(verdict: Verdict) -> VerificationReport {
        let basis = basis();
        let target = Observation {
            integration: basis.integration,
            environment: basis.environment,
            deployment: basis.deployment,
            assets: basis.assets,
            suite: basis.suite,
        };
        VerificationReport {
            before: Some(target.clone()),
            after: Some(target.clone()),
            cases: vec![CaseObservation {
                id: "AC-06".into(),
                target,
                verdict,
                details: None,
            }],
        }
    }

    fn assess_current(report: &VerificationReport) -> Assessment {
        assess(&basis(), &basis(), "impl", "qa", "qa", report)
    }

    #[test]
    fn only_the_independently_assigned_run_can_supply_current_evidence() {
        let report = report(Verdict::Pass);
        assert_eq!(
            assess(&basis(), &basis(), "impl", "qa", "other", &report),
            Assessment::Rejected(RejectionReason::UnassignedReporter)
        );
        assert_eq!(
            assess(&basis(), &basis(), "impl", "impl", "impl", &report),
            Assessment::Rejected(RejectionReason::NoIndependentVerifier)
        );
        assert_eq!(assess_current(&report), Assessment::Verified);
        assert_eq!(
            assess_current(&self::report(Verdict::Defect)),
            Assessment::ActionableFailure
        );
    }

    #[test]
    fn an_old_report_cannot_verify_changed_decisions_deployments_or_assets() {
        let mut report = report(Verdict::Pass);
        let mut new_basis = basis();
        new_basis.decision_revision += 1;
        assert_eq!(
            assess(&basis(), &new_basis, "impl", "qa", "qa", &report),
            Assessment::Stale(StaleReason::BasisChanged)
        );
        report.after.as_mut().unwrap().deployment = "wallet-service-2".into();
        assert_eq!(
            assess_current(&report),
            Assessment::Stale(StaleReason::TargetMismatch)
        );
        report.after.as_mut().unwrap().deployment = basis().deployment;
        report.cases[0].target.assets = "wallet-ui-cached".into();
        assert_eq!(
            assess_current(&report),
            Assessment::Stale(StaleReason::TargetMismatch)
        );
    }

    #[test]
    fn incomplete_observations_and_invalid_cases_do_not_count_as_defects() {
        let mut report = report(Verdict::Defect);
        assert_eq!(
            assess_current(&self::report(Verdict::Inconclusive)),
            Assessment::Incomplete(IncompleteReason::InconclusiveCase)
        );
        report.cases.push(report.cases[0].clone());
        assert_eq!(
            assess_current(&report),
            Assessment::Incomplete(IncompleteReason::InvalidCaseId)
        );
        report.after = None;
        assert_eq!(
            assess_current(&report),
            Assessment::Incomplete(IncompleteReason::MissingObservation)
        );
    }

    #[test]
    fn captured_defect_keeps_its_own_value_beside_an_inconclusive_case() {
        let mut report = report(Verdict::Defect);
        let target = report.cases[0].target.clone();
        report.cases.push(CaseObservation {
            id: "unreached-fixture".into(),
            target,
            verdict: Verdict::Inconclusive,
            details: None,
        });
        assert_eq!(assess_current(&report), Assessment::ActionableFailure);
    }
}
