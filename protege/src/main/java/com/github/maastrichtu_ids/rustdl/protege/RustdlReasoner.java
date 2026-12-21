package com.github.maastrichtu_ids.rustdl.protege;

import org.semanticweb.owlapi.model.*;
import org.semanticweb.owlapi.model.parameters.ChangeApplied;
import org.semanticweb.owlapi.reasoner.*;
import org.semanticweb.owlapi.reasoner.impl.*;
import org.semanticweb.owlapi.util.Version;

import java.nio.file.*;
import java.util.*;
import java.util.logging.Logger;

public class RustdlReasoner extends OWLReasonerBase {
    private static final Logger LOG = Logger.getLogger(RustdlReasoner.class.getName());

    private final OWLDataFactory df;
    private final long timeoutSec;
    private final long pairTimeoutMs;
    private final boolean incremental;
    private Set<OWLAxiom> snapshot;
    private Set<OWLClass> snapshotClasses;
    private boolean useSession;
    private volatile IncrementalClassifier worker;
    private volatile boolean disposed;
    // Only classification callers take this lock. Neither flush nor disposal
    // can queue behind a native call (or vice versa on the OWLAPI monitor).
    private final Object computation = new Object();
    private final Object pendingLock = new Object();
    private Map<OWLAxiom, Boolean> pending = new HashMap<>();
    private Set<OWLAxiom> replacement;
    private volatile boolean dirty;
    private volatile boolean computing;
    private volatile IncrementalClassifier inFlight;

    IncrementalClassifier workerForTest() { return worker; }

    private Set<OWLAxiom> closure() {
        return new HashSet<>(getRootOntology().getAxioms(
            org.semanticweb.owlapi.model.parameters.Imports.INCLUDED));
    }

    private void capture(Set<OWLAxiom> axioms) {
        snapshot = axioms;
        // Anonymous identifiers are scoped to one document. Keep instance
        // assertions and anonymous individuals on the snapshot path.
        useSession = axioms.stream().noneMatch(a -> a instanceof OWLIndividualAxiom
            || !a.getAnonymousIndividuals().isEmpty());
        if (!useSession) stopWorker();
        snapshotClasses = new HashSet<>();
        for (OWLAxiom ax : axioms) snapshotClasses.addAll(ax.getClassesInSignature());
    }

    @Override public void flush() {
        if (!incremental) {
            super.flush();
            return;
        }
        // OWLAPI 4.5.29 OWLReasonerBase.handleRawOntologyChanges invokes
        // flush() on delivery in NON_BUFFERING mode. Capture raw changes
        // before super.flush normalizes away axiom annotations.
        synchronized (this) {
            List<OWLOntologyChange> changes = getPendingChanges();
            super.flush();
            if (disposed || changes.isEmpty()) return;
            Map<OWLAxiom, Boolean> edits = new HashMap<>();
            Set<OWLAxiom> reset = null;
            for (OWLOntologyChange change : changes) {
                if (!change.isAxiomChange()) {
                    // Import graph and ontology identity changes can affect
                    // arbitrary axioms and require a complete closure.
                    reset = closure();
                    break;
                }
                OWLAxiom ax = change.getAxiom();
                edits.put(ax, getRootOntology().containsAxiom(ax,
                    org.semanticweb.owlapi.model.parameters.Imports.INCLUDED,
                    org.semanticweb.owlapi.model.parameters.AxiomAnnotations.CONSIDER_AXIOM_ANNOTATIONS));
            }
            synchronized (pendingLock) {
                if (reset != null) {
                    replacement = reset;
                    pending.clear();
                }
                pending.putAll(edits);
                dirty = true;
            }
        }
    }

    private void drainChanges() {
        Map<OWLAxiom, Boolean> edits;
        Set<OWLAxiom> next;
        synchronized (pendingLock) {
            next = replacement;
            replacement = null;
            edits = pending;
            pending = new HashMap<>();
            dirty = false;
        }
        if (next == null) next = new HashSet<>(snapshot);
        for (Map.Entry<OWLAxiom, Boolean> entry : edits.entrySet()) {
            if (entry.getValue()) next.add(entry.getKey());
            else next.remove(entry.getKey());
        }
        if (!next.equals(snapshot)) {
            capture(next);
            invalidate();
        }
    }

    private void stopWorker() {
        IncrementalClassifier active = worker;
        worker = null;
        if (active != null) active.close();
    }

    @Override public void dispose() {
        if (incremental) {
            disposed = true;
            interrupt();
            stopWorker();
        }
        super.dispose();
    }

    private void tryIncremental() {
        try {
            IncrementalClassifier active = worker;
            if (active == null) worker = active = new IncrementalClassifier();
            inFlight = active;
            if (disposed) throw new ReasonerInterruptedException();
            RustdlJson.ClassifyJson result = active.classify(snapshot, snapshotClasses, timeoutSec);
            if (disposed || active.cancelled()) throw new ReasonerInterruptedException();
            classifyResult = result;
        } catch (InterruptedException ex) {
            stopWorker();
            Thread.currentThread().interrupt();
            throw new ReasonerInterruptedException();
        } catch (java.util.concurrent.TimeoutException ex) {
            stopWorker();
            throw new TimeOutException();
        } catch (Exception ex) {
            boolean cancelled = disposed || (inFlight != null && inFlight.cancelled());
            stopWorker();
            if (cancelled) throw new ReasonerInterruptedException();
            LOG.warning("Incremental classification unavailable, using fresh classification: " + ex);
        } finally {
            inFlight = null;
        }
    }

    // Cache, populated by precompute (or injected in tests).
    private RustdlJson.ClassifyJson classifyResult;
    private RustdlJson.RealizeJson realizeResult;
    private RustdlJson.PropHierJson propHierResult;
    private RustdlJson.DisjointJson disjointResult;
    private RustdlJson.IndividualsJson individualsResult;
    private RustdlJson.PropertyValuesJson propValuesResult;

    // Derived indices built from classifyResult.
    private final Map<String, Node<OWLClass>> equivNodeByIri = new HashMap<>();   // iri -> its equiv-class node
    private final Map<OWLClass, Set<OWLClass>> directSupers = new HashMap<>();
    private final Map<OWLClass, Set<OWLClass>> directSubs = new HashMap<>();
    private final Set<OWLClass> unsatisfiable = new HashSet<>();
    private final Set<OWLClass> allNamed = new HashSet<>();      // named classes minus Thing/Nothing
    private final Set<OWLClass> topChildren = new HashSet<>();   // satisfiable classes with no named super
    private final Set<OWLClass> bottomLeaves = new HashSet<>();  // satisfiable classes with no named sub

    // Derived indices built from propHierResult.object_properties.
    private final Map<String, Node<OWLObjectPropertyExpression>> objEquivByIri = new HashMap<>();
    private final Map<OWLObjectProperty, Set<OWLObjectProperty>> objDirectSupers = new HashMap<>();
    private final Map<OWLObjectProperty, Set<OWLObjectProperty>> objDirectSubs = new HashMap<>();
    private final Set<OWLObjectProperty> objAllNamed = new HashSet<>();     // named obj props minus top/bottom
    private final Set<OWLObjectProperty> objTopChildren = new HashSet<>();  // props with no named super
    private final Set<OWLObjectProperty> objBottomLeaves = new HashSet<>(); // props with no named sub

    // Derived indices built from propHierResult.data_properties.
    private final Map<String, Node<OWLDataProperty>> dataEquivByIri = new HashMap<>();
    private final Map<OWLDataProperty, Set<OWLDataProperty>> dataDirectSupers = new HashMap<>();
    private final Map<OWLDataProperty, Set<OWLDataProperty>> dataDirectSubs = new HashMap<>();
    private final Set<OWLDataProperty> dataAllNamed = new HashSet<>();     // named data props minus top/bottom
    private final Set<OWLDataProperty> dataTopChildren = new HashSet<>();  // props with no named super
    private final Set<OWLDataProperty> dataBottomLeaves = new HashSet<>(); // props with no named sub

    // Derived (symmetric) adjacency built from disjointResult.
    private final Map<OWLClass, Set<OWLClass>> disjointOf = new HashMap<>();
    private final Map<OWLObjectProperty, Set<OWLObjectProperty>> disjointObjOf = new HashMap<>();
    private final Map<OWLDataProperty, Set<OWLDataProperty>> disjointDataOf = new HashMap<>();

    // Derived indices built from individualsResult.
    private final Map<String, Node<OWLNamedIndividual>> sameGroupByIri = new HashMap<>();
    private final Map<String, Set<OWLNamedIndividual>> differentOf = new HashMap<>();

    RustdlReasoner(OWLOntology rootOntology, OWLReasonerConfiguration config, BufferingMode mode) {
        super(rootOntology, config, mode);
        this.df = rootOntology.getOWLOntologyManager().getOWLDataFactory();
        this.timeoutSec = resolveTimeout(config);
        this.pairTimeoutMs = resolvePairTimeoutMs();
        incremental = Boolean.getBoolean("rustdl.incremental");
        if (incremental) capture(closure());
    }

    /** Test seam: inject canned results, skip the subprocess. */
    static RustdlReasoner forTest(OWLOntology o, RustdlJson.ClassifyJson c, RustdlJson.RealizeJson r) {
        SimpleConfiguration cfg = new SimpleConfiguration();
        RustdlReasoner reasoner = new RustdlReasoner(o, cfg, BufferingMode.BUFFERING);
        reasoner.classifyResult = c;
        reasoner.realizeResult = r;
        reasoner.rebuildIndices();
        return reasoner;
    }

    /** Test seam: as {@link #forTest(OWLOntology, RustdlJson.ClassifyJson, RustdlJson.RealizeJson)}, plus an injected property-hierarchy result. */
    static RustdlReasoner forTest(OWLOntology o, RustdlJson.ClassifyJson c, RustdlJson.RealizeJson r, RustdlJson.PropHierJson p) {
        RustdlReasoner reasoner = forTest(o, c, r);
        reasoner.propHierResult = p;
        reasoner.rebuildPropHierIndices();
        return reasoner;
    }

    /** Test seam: as {@link #forTest(OWLOntology, RustdlJson.ClassifyJson, RustdlJson.RealizeJson)}, plus an injected disjointness result. */
    static RustdlReasoner forTest(OWLOntology o, RustdlJson.ClassifyJson c, RustdlJson.RealizeJson r, RustdlJson.DisjointJson d) {
        RustdlReasoner reasoner = forTest(o, c, r);
        reasoner.disjointResult = d;
        reasoner.rebuildDisjointIndices();
        return reasoner;
    }

    /** Test seam: as {@link #forTest(OWLOntology, RustdlJson.ClassifyJson, RustdlJson.RealizeJson)}, plus an injected individuals result. */
    static RustdlReasoner forTest(OWLOntology o, RustdlJson.ClassifyJson c, RustdlJson.RealizeJson r, RustdlJson.IndividualsJson i) {
        RustdlReasoner reasoner = forTest(o, c, r);
        reasoner.individualsResult = i;
        reasoner.rebuildIndividualsIndices();
        return reasoner;
    }

    /** Test seam: as {@link #forTest(OWLOntology, RustdlJson.ClassifyJson, RustdlJson.RealizeJson)}, plus an injected property-values result. */
    static RustdlReasoner forTest(OWLOntology o, RustdlJson.ClassifyJson c, RustdlJson.RealizeJson r, RustdlJson.PropertyValuesJson v) {
        RustdlReasoner reasoner = forTest(o, c, r);
        reasoner.propValuesResult = v;
        return reasoner;
    }

    private static long resolveTimeout(OWLReasonerConfiguration config) {
        String p = System.getProperty("rustdl.timeout.seconds");
        if (p == null || p.isEmpty()) p = System.getenv("RUSTDL_TIMEOUT_SECONDS");
        if (p != null && !p.isEmpty()) try { return Long.parseLong(p); } catch (NumberFormatException ignored) {}
        return 600L;
    }

    private static long resolvePairTimeoutMs() {
        String p = System.getProperty("rustdl.pair.timeout.ms");
        if (p == null || p.isEmpty()) p = System.getenv("RUSTDL_PAIR_TIMEOUT_MS");
        if (p != null && !p.isEmpty()) try { return Long.parseLong(p); } catch (NumberFormatException ignored) {}
        return 10000L;
    }

    // ---- identity ----
    @Override public String getReasonerName() { return "rustdl"; }
    @Override public Version getReasonerVersion() { return new Version(0, 0, 0, 0); }

    // ---- precompute / buffering ----
    @Override public Set<InferenceType> getPrecomputableInferenceTypes() {
        return EnumSet.of(InferenceType.CLASS_HIERARCHY, InferenceType.CLASS_ASSERTIONS,
            InferenceType.OBJECT_PROPERTY_HIERARCHY, InferenceType.DATA_PROPERTY_HIERARCHY,
            InferenceType.DISJOINT_CLASSES, InferenceType.SAME_INDIVIDUAL,
            InferenceType.DIFFERENT_INDIVIDUALS, InferenceType.OBJECT_PROPERTY_ASSERTIONS,
            InferenceType.DATA_PROPERTY_ASSERTIONS);
    }
    @Override public boolean isPrecomputed(InferenceType type) {
        if (incremental && (dirty || computing || disposed)) return false;
        if (type == InferenceType.CLASS_HIERARCHY) return classifyResult != null;
        if (type == InferenceType.CLASS_ASSERTIONS) return realizeResult != null;
        if (type == InferenceType.OBJECT_PROPERTY_HIERARCHY || type == InferenceType.DATA_PROPERTY_HIERARCHY) {
            return propHierResult != null;
        }
        if (type == InferenceType.DISJOINT_CLASSES) return disjointResult != null;
        if (type == InferenceType.SAME_INDIVIDUAL || type == InferenceType.DIFFERENT_INDIVIDUALS) {
            return individualsResult != null;
        }
        if (type == InferenceType.OBJECT_PROPERTY_ASSERTIONS || type == InferenceType.DATA_PROPERTY_ASSERTIONS) {
            return propValuesResult != null;
        }
        return true; // unsupported types are trivially "precomputed" (empty)
    }
    @Override public void precomputeInferences(InferenceType... types) {
        if (!incremental) {
            compute(types);
            return;
        }
        synchronized (computation) {
            computing = true;
            try {
                do {
                    if (disposed) throw new IllegalStateException("reasoner disposed");
                    if (dirty) drainChanges();
                    compute(types);
                    if (disposed) throw new ReasonerInterruptedException();
                    // A concurrent flush may have advanced the buffered snapshot.
                    // Bring the worker forward before returning to the query.
                } while (dirty);
            } finally {
                computing = false;
            }
        }
    }

    private void compute(InferenceType... types) {
        Set<InferenceType> req = new HashSet<>(Arrays.asList(types));
        boolean wantHierarchy = req.contains(InferenceType.CLASS_HIERARCHY);
        boolean wantAssertions = req.contains(InferenceType.CLASS_ASSERTIONS);
        boolean wantPropHier = req.contains(InferenceType.OBJECT_PROPERTY_HIERARCHY)
            || req.contains(InferenceType.DATA_PROPERTY_HIERARCHY);
        boolean wantDisjoint = req.contains(InferenceType.DISJOINT_CLASSES);
        boolean wantIndividuals = req.contains(InferenceType.SAME_INDIVIDUAL)
            || req.contains(InferenceType.DIFFERENT_INDIVIDUALS);
        boolean wantPropValues = req.contains(InferenceType.OBJECT_PROPERTY_ASSERTIONS)
            || req.contains(InferenceType.DATA_PROPERTY_ASSERTIONS);
        boolean wantAnyNew = wantPropHier || wantDisjoint || wantIndividuals || wantPropValues;
        if (!wantHierarchy && !wantAssertions && !wantAnyNew) return;
        Path ofn = null;
        try {
            if (useSession && classifyResult == null) {
                tryIncremental();
                if (classifyResult != null) rebuildIndices();
            }
            if (incremental && classifyResult != null && !wantAssertions && !wantAnyNew) return;
            ofn = Files.createTempFile("rustdl-", ".ofn");
            if (incremental) FlattenedOntology.writeOfn(snapshot, ofn);
            else FlattenedOntology.writeOfn(getRootOntology(), ofn);
            // Classify runs whenever ANY type is requested: realize's consistency gate
            // below (and the 4 new subprocesses' gates further down) need classifyResult,
            // and rustdl's realize/property-hierarchy/disjoint/individuals/property-values
            // subcommands all error (Err(Inconsistent), non-zero exit) on an inconsistent
            // KB, so we must know consistency before ever calling any of them.
            if ((wantHierarchy || wantAssertions || wantAnyNew) && classifyResult == null) {
                classifyResult = RustdlProcess.classify(ofn, timeoutSec, pairTimeoutMs);
                for (String w : classifyWarnings(classifyResult)) LOG.warning(w);
                rebuildIndices();
            }
            if (wantAssertions && realizeResult == null
                    && classifyResult != null && classifyResult.consistent
                    && !getRootOntology().getIndividualsInSignature(true).isEmpty()) {
                realizeResult = RustdlProcess.realize(ofn, timeoutSec);
                for (String w : realizeWarnings(realizeResult, System.getenv())) {
                    LOG.warning(w);
                }
            }
            // Each of the 4 new subprocesses is gated on consistency too (mirroring the
            // realize gate above): rustdl's new subcommands return Err(Inconsistent) on an
            // inconsistent ABox, so on inconsistency we deliberately SKIP the subprocess
            // (cache stays null) and let precomputeInferences return cleanly. The
            // corresponding query method's ensureX(); throwIfInconsistent(); ordering then
            // raises the contract-correct InconsistentOntologyException at query time.
            if (wantPropHier && propHierResult == null
                    && classifyResult != null && classifyResult.consistent) {
                propHierResult = RustdlProcess.propertyHierarchy(ofn, timeoutSec);
                for (String w : surfaceWarnings("property-hierarchy", "property-hierarchy",
                        propHierResult.incomplete, propHierResult.universal_role_ordinary,
                        propHierResult.data_case_split_risk, false, null)) {
                    LOG.warning(w);
                }
                rebuildPropHierIndices();
            }
            if (wantDisjoint && disjointResult == null
                    && classifyResult != null && classifyResult.consistent) {
                disjointResult = RustdlProcess.disjoint(ofn, timeoutSec);
                for (String w : surfaceWarnings("disjoint", "disjointness",
                        disjointResult.incomplete, disjointResult.universal_role_ordinary,
                        disjointResult.data_case_split_risk,
                        disjointResult.consistency_undetermined, "a disjoint-property answer")) {
                    LOG.warning(w);
                }
                rebuildDisjointIndices();
            }
            if (wantIndividuals && individualsResult == null
                    && classifyResult != null && classifyResult.consistent) {
                individualsResult = RustdlProcess.individuals(ofn, timeoutSec);
                for (String w : surfaceWarnings("individuals", "same/different-individuals",
                        individualsResult.incomplete, individualsResult.universal_role_ordinary,
                        individualsResult.data_case_split_risk,
                        individualsResult.consistency_undetermined, "a positive answer")) {
                    LOG.warning(w);
                }
                rebuildIndividualsIndices();
            }
            if (wantPropValues && propValuesResult == null
                    && classifyResult != null && classifyResult.consistent) {
                propValuesResult = RustdlProcess.propertyValues(ofn, timeoutSec);
                for (String w : surfaceWarnings("property-values", "property-values",
                        propValuesResult.incomplete, propValuesResult.universal_role_ordinary,
                        propValuesResult.data_case_split_risk,
                        propValuesResult.consistency_undetermined, "a positive answer")) {
                    LOG.warning(w);
                }
            }
        } catch (Exception e) {
            if (incremental && (e instanceof TimeOutException || e instanceof ReasonerInterruptedException))
                throw (RuntimeException) e;
            throw new ReasonerInternalException("rustdl precompute failed: " + e.getMessage(), e);
        } finally {
            if (ofn != null) try { Files.deleteIfExists(ofn); } catch (Exception ignored) {}
        }
    }

    /**
     * The warnings a classify result warrants, one per signal. Each signal has its own
     * message because they mean different things: {@code incomplete} says a class pair
     * or probe was cut (a time budget, the node cap or the search-depth limit),
     * {@code wedge_hierarchy_blind} says role-hierarchy reasoning was skipped,
     * {@code wedge_clauses_refused} says some clauses could not be matched and never fire,
     * {@code derived_same_undecided} says some individual equalities were not decided,
     * {@code wedge_abox_blind} (#616) says a wedge model may ignore an individual's facts,
     * {@code no_verdict_pairs} (#616; rustdl exits 3 after this JSON, which
     * {@link RustdlProcess#classify} accepts) says probes ended in a likely-bug
     * {@code NoVerdict}, reported in place of the INCOMPLETE warning; the rest are the
     * #610 signals that are not cuts. Either way the hierarchy stays sound and may miss
     * subsumptions.
     */
    static List<String> classifyWarnings(RustdlJson.ClassifyJson c) {
        List<String> out = new ArrayList<>();
        // #616: a NoVerdict probe sets `incomplete` too, but no budget cut it. The JSON has
        // no cut count to subtract it from (the CLI's text output does), so with one there
        // is a single warning that says both.
        if (c.no_verdict_pairs > 0) {
            out.add(noVerdictNote("classify") + " " + c.no_verdict_pairs + " probe(s) ended "
                + "without a verdict and were left undecided ('satisfiable' / 'not subsumed'); "
                + "other class pairs may also have been cut (a time budget, the node cap or the "
                + "search-depth limit). The hierarchy is a sound under-approximation.");
        } else if (c.incomplete) {
            out.add("rustdl reports an INCOMPLETE classification (some class pairs were cut "
                + "without a verdict: a time budget, the node cap or the search-depth limit); "
                + "the hierarchy is a sound under-approximation.");
        }
        if (c.wedge_hierarchy_blind) {
            out.add("rustdl classified without role-hierarchy matching in its wedge engine "
                + "(the role closure exceeded RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE, or "
                + "RUSTDL_CLASSIFY_ROLE_HIERARCHY=0); subsumptions that need sub-role, inverse "
                + "or symmetric reasoning may be missing. The hierarchy is a sound under-approximation.");
        }
        if (c.wedge_clauses_refused > 0) {
            out.add("rustdl's wedge engine cannot match the body of " + c.wedge_clauses_refused
                + " clause(s), so they never fire and subsumptions that need them may be missing. "
                + "The hierarchy is a sound under-approximation.");
        }
        // #616: the CLI's warn_if_abox_blind, for the plugin.
        if (c.wedge_abox_blind) {
            out.add("rustdl classified with wedge models that touch a nominal while an ABox "
                + "fact did not apply in them, so a subsumption or an unsatisfiable class that "
                + "depends on an individual's facts may be missing. "
                + "RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1 in Protégé's environment decides those "
                + "classes on the main tableau, at a time cost. The hierarchy is a sound "
                + "under-approximation.");
        }
        if (c.derived_same_undecided > 0) {
            out.add("rustdl did not decide " + c.derived_same_undecided
                + " candidate individual equalit(ies) (budget or probe cap), so subsumptions "
                + "that need them may be missing. The hierarchy is a sound under-approximation.");
        }
        // #610: the signals that are not cuts, so `incomplete` stays false for them.
        String dropped = droppedSummary(c.dropped);
        if (dropped != null) {
            out.add("rustdl did not understand and left out " + dropped + "; the hierarchy is "
                + "computed over a weaker ontology, a sound under-approximation.");
        }
        if (c.universal_role_ordinary) {
            out.add(universalRoleNote("classify"));
        }
        // #589: masked by a proved inconsistency in the CLI's JSON, as the universal role.
        if (c.data_case_split_risk) {
            out.add(dataCaseSplitNote("classify"));
        }
        // Trust alone is set on almost every ontology (pizza, wine, a one-axiom file), so it
        // is not warned on by itself; the CLI prints it as a note. It is when the wedge's
        // model is of a KB weaker by refused clauses or deferred encodings (#558). Those
        // counts can undercount (some drops are not counted, json_out's field doc), so a
        // 0 is no guarantee; the warning covers the measured case only.
        if (c.relies_on_trusted_consistency
                && (c.consistency_wedge_clauses_refused > 0
                    || c.consistency_wedge_clauses_deferred > 0)) {
            out.add("rustdl took the ontology as consistent on its consistency wedge's model "
                + "alone, and that model is of a KB weaker by " + c.consistency_wedge_clauses_refused
                + " refused clause(s) and " + c.consistency_wedge_clauses_deferred
                + " deferred encoding(s), so it can hide an inconsistency. If the ontology is "
                + "inconsistent, every class is unsatisfiable, which this hierarchy does not show.");
        }
        if (c.consistency_undetermined) {
            out.add("rustdl could not establish that the ontology is consistent (a consistency "
                + "check gave up or was skipped); 'consistent' means no clash was found. If the "
                + "ontology is in fact inconsistent, every class is unsatisfiable, which this "
                + "hierarchy does not show.");
        }
        return out;
    }

    /**
     * #610: one surface's warnings: its existing INCOMPLETE warning, plus
     * {@code universal_role_ordinary}, {@code data_case_split_risk} (#589) and
     * {@code consistency_undetermined} where the surface reports them. {@code undeterminedScope} names what the latter covers on that surface
     * (e.g. "a positive answer"); null when the surface has no such field.
     */
    static List<String> surfaceWarnings(String command, String what, boolean incomplete,
            boolean universalRoleOrdinary, boolean dataCaseSplitRisk,
            boolean consistencyUndetermined, String undeterminedScope) {
        List<String> out = new ArrayList<>();
        if (incomplete) {
            out.add("rustdl reports an INCOMPLETE " + what + " result; "
                + "sound under-approximation (may miss, never wrong).");
        }
        if (universalRoleOrdinary) {
            out.add(universalRoleNote(command));
        }
        if (dataCaseSplitRisk) {
            out.add(dataCaseSplitNote(command));
        }
        if (consistencyUndetermined && undeterminedScope != null) {
            out.add("rustdl " + command + ": the KB's consistency could not be determined, so "
                + undeterminedScope + " may be the vacuous one of an inconsistent KB.");
        }
        return out;
    }

    /** #616: the CLI's {@code NO_VERDICT_NOTE}, naming the surface. */
    static String noVerdictNote(String command) {
        return "rustdl " + command + ": the tableau reached an internal limit without a verdict "
            + "(NoVerdict). This is likely a reasoner bug; please report the input.";
    }

    /** The CLI's {@code DEPTH_CUT_ADVICE}. */
    private static final String DEPTH_CUT_ADVICE = "A longer RUSTDL_REALIZE_PAIR_TIMEOUT_MS or "
        + "a larger node cap does not help with that; RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 in "
        + "Protégé's environment runs the deadline-free probe, which searches much deeper (with "
        + "no time limit).";

    /** The budget remedy, set where the plugin's rustdl reads it. */
    private static final String REALIZE_BUDGET = "Raise RUSTDL_REALIZE_PAIR_TIMEOUT_MS (default "
        + "750; 0 = unbounded) or RUSTDL_MAX_NODES in Protégé's environment.";

    /**
     * #616: the warnings a realize result warrants, one per signal, worded as the CLI's
     * notes on {@code realize} (main.rs: {@code exit_if_no_verdict}, {@code warn_probes_cut},
     * the witness-prune warning, {@code warn_direct_types_unverified},
     * {@code note_universal_role}, {@code note_data_case_split}). {@code dropped} is not
     * warned on: classify, which always runs first, already warned on the same axioms. {@code env} is the environment the rustdl child inherits
     * (Protégé's), read for the settings that change the direct-types remedy, as the CLI does.
     * {@code relies_on_trusted_consistency} is not warned on: classify ran first and warns
     * when the consistency wedge's KB is measurably weaker, and trust alone is near-universal.
     */
    static List<String> realizeWarnings(RustdlJson.RealizeJson r, java.util.Map<String, String> env) {
        List<String> out = new ArrayList<>();
        if (r.no_verdict) {
            // Implies incomplete; the CLI gives #449's note instead of the budget advice.
            out.add(noVerdictNote("realize") + " Each such probe or check took its sound "
                + "default: the listed types are sound, but some may be missing.");
        } else if (r.incomplete) {
            if (r.depth_capped) {
                out.add("rustdl realize: at least one instance probe hit the tableau's "
                    + "decision-depth limit, so types may be missing; those listed are sound. "
                    + DEPTH_CUT_ADVICE + " On realize it also takes the deadline off the "
                    + "classification step, which can then run much longer (and into this "
                    + "plugin's timeout). For a deadline or node-cap cut: " + REALIZE_BUDGET);
            } else {
                out.add("rustdl reports an INCOMPLETE instance-types result (an instance probe "
                    + "was cut: a deadline or the node cap); sound under-approximation (may "
                    + "miss, never wrong). " + REALIZE_BUDGET);
            }
        }
        if (r.witness_prune_may_drop) {
            List<String> reasons = r.witness_prune_reasons == null
                ? java.util.Collections.<String>emptyList() : r.witness_prune_reasons;
            out.add("rustdl realize: the pseudo-model prune answered \"not a type\" from a "
                + "witness model with a known reason to lack an entailed type"
                + (reasons.isEmpty() ? "" : " (" + String.join(", ", reasons) + ")")
                + ", so an entailed type may be missing; RUSTDL_PSEUDO_MODEL=0 in Protégé's "
                + "environment probes every pair instead (slower).");
        }
        if (r.direct_types_unverified) {
            out.add("rustdl realize: some individual has two direct types whose subsumption was "
                + "left undecided, so a listed direct type may be a superclass of another; every "
                + "listed type is a genuine type." + directTypesRemedy(r, env));
        }
        // `dropped` is not warned on here: realize runs only after classify on the same
        // ontology, and classify already warned on the same axioms.
        if (r.universal_role_ordinary) {
            out.add(universalRoleNote("realize"));
        }
        if (r.data_case_split_risk) {
            out.add(dataCaseSplitNote("realize"));
        }
        return out;
    }

    /** The CLI's {@code warn_direct_types_unverified} remedy (no {@code --saturation-only} here). */
    private static String directTypesRemedy(RustdlJson.RealizeJson r, java.util.Map<String, String> env) {
        String budget = " For a deadline or node-cap cut, a larger RUSTDL_REALIZE_PAIR_TIMEOUT_MS "
            + "or RUSTDL_MAX_NODES in Protégé's environment may decide it.";
        if ("0".equals(env.get("RUSTDL_REALIZE_VERIFY_DIRECT"))) {
            return " The check is off (RUSTDL_REALIZE_VERIFY_DIRECT=0); without that setting it runs.";
        }
        if (r.no_verdict || "0".equals(env.get("RUSTDL_REALIZE_PAIR_TIMEOUT_MS"))) {
            return "";
        }
        if (r.direct_types_depth_capped) {
            return " At least one check hit the tableau's decision-depth limit, where a larger "
                + "budget does not help; RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 (no deadline, a far "
                + "larger depth limit) may decide it, but can take much longer." + budget;
        }
        return budget;
    }

    /** #610: the CLI's `note_universal_role`, naming the surface. */
    static String universalRoleNote(String command) {
        return "rustdl " + command + ": owl:topObjectProperty is used here as the universal "
            + "role, which rustdl treats as an ordinary property. Positive answers are sound; "
            + "a negative answer or a missing entailment may be wrong.";
    }

    /** #589: the CLI's `note_data_case_split`, naming the surface. */
    static String dataCaseSplitNote(String command) {
        return "rustdl " + command + ": a data range here may need reasoning by cases (a range "
            + "that is not a single value meets another of its datatype), which rustdl does not "
            + "do. Positive answers are sound; a negative answer or a missing entailment may be "
            + "wrong.";
    }

    /**
     * #610: "N axiom(s) (Kind ×n, …)" for a non-empty {@code dropped} map, as the CLI's
     * stderr warning names them; null when nothing was dropped (or the field is absent).
     */
    static String droppedSummary(java.util.Map<String, Long> dropped) {
        if (dropped == null) return null;
        long total = 0;
        List<String> kinds = new ArrayList<>();
        for (java.util.Map.Entry<String, Long> e : new java.util.TreeMap<>(dropped).entrySet()) {
            long n = e.getValue() == null ? 0 : e.getValue();
            if (n > 0) {
                total += n;
                kinds.add(e.getKey() + " ×" + n);
            }
        }
        return total == 0 ? null : total + " axiom(s) (" + String.join(", ", kinds) + ")";
    }

    /** Ensure classify ran (lazy precompute for a supported query issued before precomputeInferences). */
    private void ensureClassified() {
        if (!isPrecomputed(InferenceType.CLASS_HIERARCHY)) precomputeInferences(InferenceType.CLASS_HIERARCHY);
    }
    private void ensureRealized() {
        if (!isPrecomputed(InferenceType.CLASS_ASSERTIONS)) precomputeInferences(InferenceType.CLASS_ASSERTIONS);
    }
    /** Ensure the property hierarchy ran (lazy precompute). */
    private void ensurePropHier() {
        if (!isPrecomputed(InferenceType.OBJECT_PROPERTY_HIERARCHY)) precomputeInferences(InferenceType.OBJECT_PROPERTY_HIERARCHY);
    }
    /** Ensure disjointness ran (lazy precompute). */
    private void ensureDisjoint() {
        if (!isPrecomputed(InferenceType.DISJOINT_CLASSES)) precomputeInferences(InferenceType.DISJOINT_CLASSES);
    }
    /** Ensure same/different individuals ran (lazy precompute). */
    private void ensureIndividuals() {
        if (!isPrecomputed(InferenceType.SAME_INDIVIDUAL)) precomputeInferences(InferenceType.SAME_INDIVIDUAL);
    }
    /** Ensure object/data property values ran (lazy precompute). */
    private void ensurePropValues() {
        if (!isPrecomputed(InferenceType.OBJECT_PROPERTY_ASSERTIONS)) precomputeInferences(InferenceType.OBJECT_PROPERTY_ASSERTIONS);
    }

    @Override protected void handleChanges(Set<OWLAxiom> added, Set<OWLAxiom> removed) {
        if (!incremental) invalidate();
    }

    private void invalidate() {
        classifyResult = null;
        realizeResult = null;
        propHierResult = null;
        disjointResult = null;
        individualsResult = null;
        propValuesResult = null;
        equivNodeByIri.clear(); directSupers.clear(); directSubs.clear(); unsatisfiable.clear();
        allNamed.clear(); topChildren.clear(); bottomLeaves.clear();
        objEquivByIri.clear(); objDirectSupers.clear(); objDirectSubs.clear();
        objAllNamed.clear(); objTopChildren.clear(); objBottomLeaves.clear();
        dataEquivByIri.clear(); dataDirectSupers.clear(); dataDirectSubs.clear();
        dataAllNamed.clear(); dataTopChildren.clear(); dataBottomLeaves.clear();
        disjointOf.clear(); disjointObjOf.clear(); disjointDataOf.clear();
        sameGroupByIri.clear(); differentOf.clear();
    }

    // ---- index building from classifyResult ----
    private void rebuildIndices() {
        equivNodeByIri.clear(); directSupers.clear(); directSubs.clear(); unsatisfiable.clear();
        allNamed.clear(); topChildren.clear(); bottomLeaves.clear();
        if (classifyResult == null) return;
        for (String iri : orEmpty(classifyResult.unsatisfiable)) unsatisfiable.add(clazz(iri));
        // equivalence nodes
        for (List<String> group : orEmpty(classifyResult.equivalent_groups)) {
            Set<OWLClass> members = new HashSet<>();
            for (String iri : group) members.add(clazz(iri));
            Node<OWLClass> node = new OWLClassNode(members);
            for (OWLClass c : members) equivNodeByIri.put(c.getIRI().toString(), node);
        }
        // direct subsumption edges
        for (List<String> edge : orEmpty(classifyResult.direct_subsumptions)) {
            OWLClass sub = clazz(edge.get(0)), sup = clazz(edge.get(1));
            if (unsatisfiable.contains(sub) || unsatisfiable.contains(sup)) continue; // degenerate ⊥⊑ edge, not a Hasse edge
            directSupers.computeIfAbsent(sub, k -> new HashSet<>()).add(sup);
            directSubs.computeIfAbsent(sup, k -> new HashSet<>()).add(sub);
        }
        // collect every named class mentioned anywhere (signature + JSON), minus Thing/Nothing
        allNamed.addAll(incremental ? snapshotClasses : getRootOntology().getClassesInSignature(org.semanticweb.owlapi.model.parameters.Imports.INCLUDED));
        for (String iri : orEmpty(classifyResult.unsatisfiable)) allNamed.add(clazz(iri));
        for (List<String> g : orEmpty(classifyResult.equivalent_groups)) for (String iri : g) allNamed.add(clazz(iri));
        for (List<String> e : orEmpty(classifyResult.direct_subsumptions)) { allNamed.add(clazz(e.get(0))); allNamed.add(clazz(e.get(1))); }
        allNamed.remove(df.getOWLThing());
        allNamed.remove(df.getOWLNothing());
        for (OWLClass c : allNamed) {
            if (unsatisfiable.contains(c)) continue;                 // unsat ≡ Nothing, not a real hierarchy node
            if (directSupers.getOrDefault(c, java.util.Collections.emptySet()).isEmpty()) topChildren.add(c);
            if (directSubs.getOrDefault(c, java.util.Collections.emptySet()).isEmpty()) bottomLeaves.add(c);
        }
    }
    private OWLClass clazz(String iri) { return df.getOWLClass(IRI.create(iri)); }
    private static <T> List<T> orEmpty(List<T> l) { return l == null ? Collections.emptyList() : l; }

    // ---- index building from propHierResult ----
    private void rebuildPropHierIndices() {
        objEquivByIri.clear(); objDirectSupers.clear(); objDirectSubs.clear();
        objAllNamed.clear(); objTopChildren.clear(); objBottomLeaves.clear();
        dataEquivByIri.clear(); dataDirectSupers.clear(); dataDirectSubs.clear();
        dataAllNamed.clear(); dataTopChildren.clear(); dataBottomLeaves.clear();
        if (propHierResult == null) return;
        RustdlJson.PropHierSide obj = propHierResult.object_properties;
        if (obj != null) {
            for (List<String> group : orEmpty(obj.equivalent_groups)) {
                Set<OWLObjectPropertyExpression> members = new HashSet<>();
                for (String iri : group) members.add(objProp(iri));
                Node<OWLObjectPropertyExpression> node = new OWLObjectPropertyNode(members);
                for (OWLObjectPropertyExpression m : members) objEquivByIri.put(m.asOWLObjectProperty().getIRI().toString(), node);
            }
            for (List<String> edge : orEmpty(obj.direct_subsumptions)) {
                OWLObjectProperty sub = objProp(edge.get(0)), sup = objProp(edge.get(1));
                objDirectSupers.computeIfAbsent(sub, k -> new HashSet<>()).add(sup);
                objDirectSubs.computeIfAbsent(sup, k -> new HashSet<>()).add(sub);
            }
            objAllNamed.addAll(getRootOntology().getObjectPropertiesInSignature(org.semanticweb.owlapi.model.parameters.Imports.INCLUDED));
            for (List<String> g : orEmpty(obj.equivalent_groups)) for (String iri : g) objAllNamed.add(objProp(iri));
            for (List<String> e : orEmpty(obj.direct_subsumptions)) { objAllNamed.add(objProp(e.get(0))); objAllNamed.add(objProp(e.get(1))); }
            objAllNamed.remove(df.getOWLTopObjectProperty());
            objAllNamed.remove(df.getOWLBottomObjectProperty());
            for (OWLObjectProperty p : objAllNamed) {
                if (objDirectSupers.getOrDefault(p, Collections.emptySet()).isEmpty()) objTopChildren.add(p);
                if (objDirectSubs.getOrDefault(p, Collections.emptySet()).isEmpty()) objBottomLeaves.add(p);
            }
        }
        RustdlJson.PropHierSide data = propHierResult.data_properties;
        if (data != null) {
            for (List<String> group : orEmpty(data.equivalent_groups)) {
                Set<OWLDataProperty> members = new HashSet<>();
                for (String iri : group) members.add(dataProp(iri));
                Node<OWLDataProperty> node = new OWLDataPropertyNode(members);
                for (OWLDataProperty m : members) dataEquivByIri.put(m.getIRI().toString(), node);
            }
            for (List<String> edge : orEmpty(data.direct_subsumptions)) {
                OWLDataProperty sub = dataProp(edge.get(0)), sup = dataProp(edge.get(1));
                dataDirectSupers.computeIfAbsent(sub, k -> new HashSet<>()).add(sup);
                dataDirectSubs.computeIfAbsent(sup, k -> new HashSet<>()).add(sub);
            }
            dataAllNamed.addAll(getRootOntology().getDataPropertiesInSignature(org.semanticweb.owlapi.model.parameters.Imports.INCLUDED));
            for (List<String> g : orEmpty(data.equivalent_groups)) for (String iri : g) dataAllNamed.add(dataProp(iri));
            for (List<String> e : orEmpty(data.direct_subsumptions)) { dataAllNamed.add(dataProp(e.get(0))); dataAllNamed.add(dataProp(e.get(1))); }
            dataAllNamed.remove(df.getOWLTopDataProperty());
            dataAllNamed.remove(df.getOWLBottomDataProperty());
            for (OWLDataProperty p : dataAllNamed) {
                if (dataDirectSupers.getOrDefault(p, Collections.emptySet()).isEmpty()) dataTopChildren.add(p);
                if (dataDirectSubs.getOrDefault(p, Collections.emptySet()).isEmpty()) dataBottomLeaves.add(p);
            }
        }
    }
    private OWLObjectProperty objProp(String iri) { return df.getOWLObjectProperty(IRI.create(iri)); }
    private OWLDataProperty dataProp(String iri) { return df.getOWLDataProperty(IRI.create(iri)); }

    // ---- index building from disjointResult ----
    /** Symmetric adjacency: each rustdl `[X,Y]` pair means Y is disjoint with X AND X is disjoint with Y. */
    private void rebuildDisjointIndices() {
        disjointOf.clear(); disjointObjOf.clear(); disjointDataOf.clear();
        if (disjointResult == null) return;
        for (List<String> pair : orEmpty(disjointResult.disjoint_classes)) {
            OWLClass a = clazz(pair.get(0)), b = clazz(pair.get(1));
            disjointOf.computeIfAbsent(a, k -> new HashSet<>()).add(b);
            disjointOf.computeIfAbsent(b, k -> new HashSet<>()).add(a);
        }
        for (List<String> pair : orEmpty(disjointResult.disjoint_object_properties)) {
            OWLObjectProperty a = objProp(pair.get(0)), b = objProp(pair.get(1));
            disjointObjOf.computeIfAbsent(a, k -> new HashSet<>()).add(b);
            disjointObjOf.computeIfAbsent(b, k -> new HashSet<>()).add(a);
        }
        for (List<String> pair : orEmpty(disjointResult.disjoint_data_properties)) {
            OWLDataProperty a = dataProp(pair.get(0)), b = dataProp(pair.get(1));
            disjointDataOf.computeIfAbsent(a, k -> new HashSet<>()).add(b);
            disjointDataOf.computeIfAbsent(b, k -> new HashSet<>()).add(a);
        }
    }

    // ---- index building from individualsResult ----
    /**
     * Each `same_groups` entry becomes ONE shared {@link OWLNamedIndividualNode} over its
     * members, keyed by every member's IRI string. `differentOf` is a symmetric adjacency
     * built from `different_pairs` (each `[X,Y]` ⇒ Y ∈ differentOf(X) and X ∈ differentOf(Y)).
     */
    private void rebuildIndividualsIndices() {
        sameGroupByIri.clear(); differentOf.clear();
        if (individualsResult == null) return;
        for (List<String> group : orEmpty(individualsResult.same_groups)) {
            Set<OWLNamedIndividual> members = new HashSet<>();
            for (String iri : group) members.add(namedIndividual(iri));
            Node<OWLNamedIndividual> node = new OWLNamedIndividualNode(members);
            for (OWLNamedIndividual i : members) sameGroupByIri.put(i.getIRI().toString(), node);
        }
        for (List<String> pair : orEmpty(individualsResult.different_pairs)) {
            OWLNamedIndividual a = namedIndividual(pair.get(0)), b = namedIndividual(pair.get(1));
            differentOf.computeIfAbsent(a.getIRI().toString(), k -> new HashSet<>()).add(b);
            differentOf.computeIfAbsent(b.getIRI().toString(), k -> new HashSet<>()).add(a);
        }
    }
    private OWLNamedIndividual namedIndividual(String iri) { return df.getOWLNamedIndividual(IRI.create(iri)); }

    private Node<OWLObjectPropertyExpression> objEquivNodeOf(OWLObjectProperty p) {
        Node<OWLObjectPropertyExpression> n = objEquivByIri.get(p.getIRI().toString());
        return n != null ? n : new OWLObjectPropertyNode(p);
    }
    private Node<OWLDataProperty> dataEquivNodeOf(OWLDataProperty p) {
        Node<OWLDataProperty> n = dataEquivByIri.get(p.getIRI().toString());
        return n != null ? n : new OWLDataPropertyNode(p);
    }
    private Node<OWLObjectPropertyExpression> objTopNode() { return new OWLObjectPropertyNode(df.getOWLTopObjectProperty()); }
    private Node<OWLObjectPropertyExpression> objBottomNode() { return new OWLObjectPropertyNode(df.getOWLBottomObjectProperty()); }
    private Node<OWLDataProperty> dataTopNode() { return new OWLDataPropertyNode(df.getOWLTopDataProperty()); }
    private Node<OWLDataProperty> dataBottomNode() { return new OWLDataPropertyNode(df.getOWLBottomDataProperty()); }
    private Set<Node<OWLObjectPropertyExpression>> objNodesOf(java.util.Collection<OWLObjectProperty> ps) {
        Set<Node<OWLObjectPropertyExpression>> s = new HashSet<>();
        for (OWLObjectProperty p : ps) s.add(objEquivNodeOf(p));
        return s;
    }
    private Set<Node<OWLDataProperty>> dataNodesOf(java.util.Collection<OWLDataProperty> ps) {
        Set<Node<OWLDataProperty>> s = new HashSet<>();
        for (OWLDataProperty p : ps) s.add(dataEquivNodeOf(p));
        return s;
    }
    /** named ancestors/descendants of `start` as equivalence nodes (direct or transitive). Mirrors walkNodes. */
    private Set<Node<OWLObjectPropertyExpression>> walkObjProps(OWLObjectProperty start, Map<OWLObjectProperty, Set<OWLObjectProperty>> edges, boolean direct) {
        Set<OWLObjectProperty> reached = new HashSet<>();
        Deque<OWLObjectProperty> stack = new ArrayDeque<>(edges.getOrDefault(start, java.util.Collections.emptySet()));
        while (!stack.isEmpty()) {
            OWLObjectProperty p = stack.pop();
            if (!reached.add(p)) continue;
            if (!direct) stack.addAll(edges.getOrDefault(p, java.util.Collections.emptySet()));
        }
        return objNodesOf(reached);
    }
    /** named ancestors/descendants of `start` as equivalence nodes (direct or transitive). Mirrors walkNodes. */
    private Set<Node<OWLDataProperty>> walkDataProps(OWLDataProperty start, Map<OWLDataProperty, Set<OWLDataProperty>> edges, boolean direct) {
        Set<OWLDataProperty> reached = new HashSet<>();
        Deque<OWLDataProperty> stack = new ArrayDeque<>(edges.getOrDefault(start, java.util.Collections.emptySet()));
        while (!stack.isEmpty()) {
            OWLDataProperty p = stack.pop();
            if (!reached.add(p)) continue;
            if (!direct) stack.addAll(edges.getOrDefault(p, java.util.Collections.emptySet()));
        }
        return dataNodesOf(reached);
    }

    private Node<OWLClass> equivNodeOf(OWLClass c) {
        if (unsatisfiable.contains(c) || c.isOWLNothing()) return bottomNode();
        Node<OWLClass> n = equivNodeByIri.get(c.getIRI().toString());
        return n != null ? n : new OWLClassNode(c);
    }

    private void throwIfInconsistent() {
        if (!isConsistent()) throw new InconsistentOntologyException();
    }
    private Node<OWLClass> topNode() { return new OWLClassNode(df.getOWLThing()); }
    private Node<OWLClass> bottomNode() {
        Set<OWLClass> all = new HashSet<>(unsatisfiable); all.add(df.getOWLNothing()); return new OWLClassNode(all);
    }
    private Set<Node<OWLClass>> nodesOf(java.util.Collection<OWLClass> cs) {
        Set<Node<OWLClass>> s = new HashSet<>();
        for (OWLClass c : cs) s.add(equivNodeOf(c));
        return s;
    }
    /** named ancestors/descendants of `start` as equivalence nodes (direct or transitive). */
    private Set<Node<OWLClass>> walkNodes(OWLClass start, Map<OWLClass, Set<OWLClass>> edges, boolean direct) {
        Set<OWLClass> reached = new HashSet<>();
        Deque<OWLClass> stack = new ArrayDeque<>(edges.getOrDefault(start, java.util.Collections.emptySet()));
        while (!stack.isEmpty()) {
            OWLClass c = stack.pop();
            if (!reached.add(c)) continue;
            if (!direct) stack.addAll(edges.getOrDefault(c, java.util.Collections.emptySet()));
        }
        return nodesOf(reached);
    }

    // ---- consistency / satisfiability ----
    @Override public boolean isConsistent() {
        ensureClassified();
        return classifyResult.consistent;
    }
    @Override public boolean isSatisfiable(OWLClassExpression ce) {
        if (ce.isAnonymous()) throw new UnsupportedOperationException("rustdl answers satisfiability only for named classes");
        ensureClassified(); throwIfInconsistent();
        OWLClass c = ce.asOWLClass();
        if (c.isOWLNothing()) return false;
        if (c.isOWLThing()) return true;
        return !unsatisfiable.contains(c);
    }

    @Override public Node<OWLClass> getUnsatisfiableClasses() { ensureClassified(); return bottomNode(); }

    // ---- class hierarchy ----
    @Override public Node<OWLClass> getTopClassNode() { return topNode(); }
    @Override public Node<OWLClass> getBottomClassNode() { ensureClassified(); return bottomNode(); }

    @Override public Node<OWLClass> getEquivalentClasses(OWLClassExpression ce) {
        if (ce.isAnonymous()) return new OWLClassNode();
        ensureClassified(); throwIfInconsistent();
        OWLClass c = ce.asOWLClass();
        if (c.isOWLThing()) return topNode();
        if (c.isOWLNothing() || unsatisfiable.contains(c)) return bottomNode();
        return equivNodeOf(c);
    }

    @Override public NodeSet<OWLClass> getSuperClasses(OWLClassExpression ce, boolean direct) {
        if (ce.isAnonymous()) return new OWLClassNodeSet();
        ensureClassified(); throwIfInconsistent();
        OWLClass c = ce.asOWLClass();
        if (c.isOWLThing()) return new OWLClassNodeSet();
        if (c.isOWLNothing() || unsatisfiable.contains(c)) {
            if (direct) {
                return bottomLeaves.isEmpty() ? new OWLClassNodeSet(topNode()) : new OWLClassNodeSet(nodesOf(bottomLeaves));
            }
            Set<Node<OWLClass>> nodes = new HashSet<>();
            for (OWLClass n : allNamed) if (!unsatisfiable.contains(n)) nodes.add(equivNodeOf(n));
            nodes.add(topNode());
            return new OWLClassNodeSet(nodes);
        }
        if (direct) {
            if (directSupers.getOrDefault(c, java.util.Collections.emptySet()).isEmpty()) return new OWLClassNodeSet(topNode());
            return new OWLClassNodeSet(walkNodes(c, directSupers, true));
        }
        Set<Node<OWLClass>> nodes = walkNodes(c, directSupers, false);
        nodes.add(topNode());
        return new OWLClassNodeSet(nodes);
    }

    @Override public NodeSet<OWLClass> getSubClasses(OWLClassExpression ce, boolean direct) {
        if (ce.isAnonymous()) return new OWLClassNodeSet();
        ensureClassified(); throwIfInconsistent();
        OWLClass c = ce.asOWLClass();
        if (c.isOWLNothing()) return new OWLClassNodeSet();
        if (c.isOWLThing()) {
            if (direct) {
                return topChildren.isEmpty() ? new OWLClassNodeSet(bottomNode()) : new OWLClassNodeSet(nodesOf(topChildren));
            }
            Set<Node<OWLClass>> nodes = new HashSet<>();
            for (OWLClass n : allNamed) if (!unsatisfiable.contains(n)) nodes.add(equivNodeOf(n));
            nodes.add(bottomNode());
            return new OWLClassNodeSet(nodes);
        }
        if (unsatisfiable.contains(c)) return new OWLClassNodeSet();  // unsat ≡ Nothing: no proper subclasses
        if (direct) {
            if (directSubs.getOrDefault(c, java.util.Collections.emptySet()).isEmpty()) return new OWLClassNodeSet(bottomNode());
            return new OWLClassNodeSet(walkNodes(c, directSubs, true));
        }
        Set<Node<OWLClass>> nodes = walkNodes(c, directSubs, false);
        nodes.add(bottomNode());
        return new OWLClassNodeSet(nodes);
    }

    /**
     * v1 reports the directly-entailed disjoint NAMED classes from rustdl's `disjoint_classes`
     * pairs, grouped into their equivalence nodes — a sound under-approximation. (The full
     * OWLReasoner contract also expects subclasses of each disjoint class in the result; that
     * transitive closure over directSubs is not computed here yet.)
     */
    @Override public NodeSet<OWLClass> getDisjointClasses(OWLClassExpression ce) {
        if (ce.isAnonymous()) return new OWLClassNodeSet();
        ensureDisjoint(); throwIfInconsistent();
        Set<Node<OWLClass>> nodes = new HashSet<>();
        for (OWLClass d : disjointOf.getOrDefault(ce.asOWLClass(), Collections.emptySet())) {
            nodes.add(equivNodeOf(d));
        }
        return new OWLClassNodeSet(nodes);
    }

    // ---- individuals ----
    @Override public NodeSet<OWLClass> getTypes(OWLNamedIndividual ind, boolean direct) {
        ensureClassified(); throwIfInconsistent(); ensureRealized();
        if (realizeResult == null) return new OWLClassNodeSet();
        for (RustdlJson.IndividualJson i : orEmpty(realizeResult.individuals)) {
            if (i.iri.equals(ind.getIRI().toString())) {
                List<String> src = direct ? i.direct_types : i.types;
                Set<Node<OWLClass>> nodes = new HashSet<>();
                for (String iri : orEmpty(src)) nodes.add(equivNodeOf(clazz(iri)));
                return new OWLClassNodeSet(nodes);
            }
        }
        return new OWLClassNodeSet();
    }
    @Override public NodeSet<OWLNamedIndividual> getInstances(OWLClassExpression ce, boolean direct) {
        if (ce.isAnonymous()) return new OWLNamedIndividualNodeSet();
        ensureClassified(); throwIfInconsistent(); ensureRealized();
        if (realizeResult == null) return new OWLNamedIndividualNodeSet();
        String target = ce.asOWLClass().getIRI().toString();
        Set<Node<OWLNamedIndividual>> nodes = new HashSet<>();
        for (RustdlJson.IndividualJson i : orEmpty(realizeResult.individuals)) {
            List<String> src = direct ? i.direct_types : i.types;
            if (orEmpty(src).contains(target)) {
                nodes.add(new OWLNamedIndividualNode(df.getOWLNamedIndividual(IRI.create(i.iri))));
            }
        }
        return new OWLNamedIndividualNodeSet(nodes);
    }

    // ---- entailment ----
    @Override public boolean isEntailmentCheckingSupported(AxiomType<?> axiomType) {
        return axiomType == AxiomType.SUBCLASS_OF;
    }
    @Override public boolean isEntailed(OWLAxiom axiom) {
        ensureClassified(); throwIfInconsistent();
        if (axiom instanceof OWLSubClassOfAxiom) {
            OWLSubClassOfAxiom sc = (OWLSubClassOfAxiom) axiom;
            if (sc.getSubClass().isAnonymous() || sc.getSuperClass().isAnonymous()) {
                throw new UnsupportedOperationException("rustdl entails only named SubClassOf");
            }
            if (sc.getSuperClass().asOWLClass().isOWLThing()) return true;
            return getSuperClasses(sc.getSubClass(), false).containsEntity(sc.getSuperClass().asOWLClass())
                || getEquivalentClasses(sc.getSubClass()).contains(sc.getSuperClass().asOWLClass());
        }
        throw new UnsupportedOperationException("rustdl entails only SubClassOf axioms");
    }
    @Override public boolean isEntailed(Set<? extends OWLAxiom> axioms) {
        for (OWLAxiom a : axioms) if (!isEntailed(a)) return false;
        return true;
    }

    // ---- interrupt / precompute misc ----
    @Override public void interrupt() {
        IncrementalClassifier active = inFlight;
        if (active != null) active.cancel();
    }

    // ---- object/data property hierarchy (cache-backed) ----
    @Override public Node<OWLObjectPropertyExpression> getTopObjectPropertyNode() { return objTopNode(); }
    @Override public Node<OWLObjectPropertyExpression> getBottomObjectPropertyNode() { return objBottomNode(); }

    @Override public Node<OWLObjectPropertyExpression> getEquivalentObjectProperties(OWLObjectPropertyExpression pe) {
        if (pe.isAnonymous()) return new OWLObjectPropertyNode();
        ensurePropHier(); throwIfInconsistent();
        OWLObjectProperty p = pe.asOWLObjectProperty();
        if (p.isOWLTopObjectProperty()) return objTopNode();
        if (p.isOWLBottomObjectProperty()) return objBottomNode();
        return objEquivNodeOf(p);
    }

    @Override public NodeSet<OWLObjectPropertyExpression> getSuperObjectProperties(OWLObjectPropertyExpression pe, boolean direct) {
        if (pe.isAnonymous()) return new OWLObjectPropertyNodeSet();
        ensurePropHier(); throwIfInconsistent();
        OWLObjectProperty p = pe.asOWLObjectProperty();
        if (p.isOWLTopObjectProperty()) return new OWLObjectPropertyNodeSet();
        if (p.isOWLBottomObjectProperty()) {
            if (direct) {
                return objBottomLeaves.isEmpty() ? new OWLObjectPropertyNodeSet(objTopNode()) : new OWLObjectPropertyNodeSet(objNodesOf(objBottomLeaves));
            }
            Set<Node<OWLObjectPropertyExpression>> nodes = new HashSet<>();
            for (OWLObjectProperty n : objAllNamed) nodes.add(objEquivNodeOf(n));
            nodes.add(objTopNode());
            return new OWLObjectPropertyNodeSet(nodes);
        }
        if (direct) {
            if (objDirectSupers.getOrDefault(p, Collections.emptySet()).isEmpty()) return new OWLObjectPropertyNodeSet(objTopNode());
            return new OWLObjectPropertyNodeSet(walkObjProps(p, objDirectSupers, true));
        }
        Set<Node<OWLObjectPropertyExpression>> nodes = walkObjProps(p, objDirectSupers, false);
        nodes.add(objTopNode());
        return new OWLObjectPropertyNodeSet(nodes);
    }

    @Override public NodeSet<OWLObjectPropertyExpression> getSubObjectProperties(OWLObjectPropertyExpression pe, boolean direct) {
        if (pe.isAnonymous()) return new OWLObjectPropertyNodeSet();
        ensurePropHier(); throwIfInconsistent();
        OWLObjectProperty p = pe.asOWLObjectProperty();
        if (p.isOWLBottomObjectProperty()) return new OWLObjectPropertyNodeSet();
        if (p.isOWLTopObjectProperty()) {
            if (direct) {
                return objTopChildren.isEmpty() ? new OWLObjectPropertyNodeSet(objBottomNode()) : new OWLObjectPropertyNodeSet(objNodesOf(objTopChildren));
            }
            Set<Node<OWLObjectPropertyExpression>> nodes = new HashSet<>();
            for (OWLObjectProperty n : objAllNamed) nodes.add(objEquivNodeOf(n));
            nodes.add(objBottomNode());
            return new OWLObjectPropertyNodeSet(nodes);
        }
        if (direct) {
            if (objDirectSubs.getOrDefault(p, Collections.emptySet()).isEmpty()) return new OWLObjectPropertyNodeSet(objBottomNode());
            return new OWLObjectPropertyNodeSet(walkObjProps(p, objDirectSubs, true));
        }
        Set<Node<OWLObjectPropertyExpression>> nodes = walkObjProps(p, objDirectSubs, false);
        nodes.add(objBottomNode());
        return new OWLObjectPropertyNodeSet(nodes);
    }

    /** v1 reports the directly-entailed disjoint NAMED object properties (sound under-approximation; no subproperty closure). */
    @Override public NodeSet<OWLObjectPropertyExpression> getDisjointObjectProperties(OWLObjectPropertyExpression pe) {
        if (pe.isAnonymous()) return new OWLObjectPropertyNodeSet();
        ensureDisjoint(); throwIfInconsistent();
        Set<Node<OWLObjectPropertyExpression>> nodes = new HashSet<>();
        for (OWLObjectProperty d : disjointObjOf.getOrDefault(pe.asOWLObjectProperty(), Collections.emptySet())) {
            nodes.add(objEquivNodeOf(d));
        }
        return new OWLObjectPropertyNodeSet(nodes);
    }
    @Override public Node<OWLObjectPropertyExpression> getInverseObjectProperties(OWLObjectPropertyExpression pe) { return new OWLObjectPropertyNode(pe.getInverseProperty()); }
    @Override public NodeSet<OWLClass> getObjectPropertyDomains(OWLObjectPropertyExpression pe, boolean direct) { return new OWLClassNodeSet(); }
    @Override public NodeSet<OWLClass> getObjectPropertyRanges(OWLObjectPropertyExpression pe, boolean direct) { return new OWLClassNodeSet(); }

    @Override public Node<OWLDataProperty> getTopDataPropertyNode() { return dataTopNode(); }
    @Override public Node<OWLDataProperty> getBottomDataPropertyNode() { return dataBottomNode(); }

    @Override public Node<OWLDataProperty> getEquivalentDataProperties(OWLDataProperty p) {
        ensurePropHier(); throwIfInconsistent();
        if (p.isOWLTopDataProperty()) return dataTopNode();
        if (p.isOWLBottomDataProperty()) return dataBottomNode();
        return dataEquivNodeOf(p);
    }

    @Override public NodeSet<OWLDataProperty> getSuperDataProperties(OWLDataProperty p, boolean direct) {
        ensurePropHier(); throwIfInconsistent();
        if (p.isOWLTopDataProperty()) return new OWLDataPropertyNodeSet();
        if (p.isOWLBottomDataProperty()) {
            if (direct) {
                return dataBottomLeaves.isEmpty() ? new OWLDataPropertyNodeSet(dataTopNode()) : new OWLDataPropertyNodeSet(dataNodesOf(dataBottomLeaves));
            }
            Set<Node<OWLDataProperty>> nodes = new HashSet<>();
            for (OWLDataProperty n : dataAllNamed) nodes.add(dataEquivNodeOf(n));
            nodes.add(dataTopNode());
            return new OWLDataPropertyNodeSet(nodes);
        }
        if (direct) {
            if (dataDirectSupers.getOrDefault(p, Collections.emptySet()).isEmpty()) return new OWLDataPropertyNodeSet(dataTopNode());
            return new OWLDataPropertyNodeSet(walkDataProps(p, dataDirectSupers, true));
        }
        Set<Node<OWLDataProperty>> nodes = walkDataProps(p, dataDirectSupers, false);
        nodes.add(dataTopNode());
        return new OWLDataPropertyNodeSet(nodes);
    }

    @Override public NodeSet<OWLDataProperty> getSubDataProperties(OWLDataProperty p, boolean direct) {
        ensurePropHier(); throwIfInconsistent();
        if (p.isOWLBottomDataProperty()) return new OWLDataPropertyNodeSet();
        if (p.isOWLTopDataProperty()) {
            if (direct) {
                return dataTopChildren.isEmpty() ? new OWLDataPropertyNodeSet(dataBottomNode()) : new OWLDataPropertyNodeSet(dataNodesOf(dataTopChildren));
            }
            Set<Node<OWLDataProperty>> nodes = new HashSet<>();
            for (OWLDataProperty n : dataAllNamed) nodes.add(dataEquivNodeOf(n));
            nodes.add(dataBottomNode());
            return new OWLDataPropertyNodeSet(nodes);
        }
        if (direct) {
            if (dataDirectSubs.getOrDefault(p, Collections.emptySet()).isEmpty()) return new OWLDataPropertyNodeSet(dataBottomNode());
            return new OWLDataPropertyNodeSet(walkDataProps(p, dataDirectSubs, true));
        }
        Set<Node<OWLDataProperty>> nodes = walkDataProps(p, dataDirectSubs, false);
        nodes.add(dataBottomNode());
        return new OWLDataPropertyNodeSet(nodes);
    }

    /** v1 reports the directly-entailed disjoint NAMED data properties (sound under-approximation; no subproperty closure). */
    @Override public NodeSet<OWLDataProperty> getDisjointDataProperties(OWLDataPropertyExpression pe) {
        if (pe.isAnonymous()) return new OWLDataPropertyNodeSet();
        ensureDisjoint(); throwIfInconsistent();
        Set<Node<OWLDataProperty>> nodes = new HashSet<>();
        for (OWLDataProperty d : disjointDataOf.getOrDefault(pe.asOWLDataProperty(), Collections.emptySet())) {
            nodes.add(dataEquivNodeOf(d));
        }
        return new OWLDataPropertyNodeSet(nodes);
    }
    @Override public NodeSet<OWLClass> getDataPropertyDomains(OWLDataProperty pe, boolean direct) { return new OWLClassNodeSet(); }
    @Override public NodeSet<OWLNamedIndividual> getObjectPropertyValues(OWLNamedIndividual ind, OWLObjectPropertyExpression pe) {
        if (pe.isAnonymous()) return new OWLNamedIndividualNodeSet();
        ensurePropValues(); throwIfInconsistent();
        String s = ind.getIRI().toString(), p = pe.asOWLObjectProperty().getIRI().toString();
        Set<Node<OWLNamedIndividual>> nodes = new HashSet<>();
        for (List<String> t : orEmpty(propValuesResult == null ? null : propValuesResult.object_property_values)) {
            if (t.get(0).equals(s) && t.get(1).equals(p))
                nodes.add(new OWLNamedIndividualNode(df.getOWLNamedIndividual(IRI.create(t.get(2)))));
        }
        return new OWLNamedIndividualNodeSet(nodes);
    }
    @Override public Set<OWLLiteral> getDataPropertyValues(OWLNamedIndividual ind, OWLDataProperty pe) {
        ensurePropValues(); throwIfInconsistent();
        String s = ind.getIRI().toString(), p = pe.getIRI().toString();
        Set<OWLLiteral> out = new HashSet<>();
        for (List<String> q : orEmpty(propValuesResult == null ? null : propValuesResult.data_property_values)) {
            if (q.get(0).equals(s) && q.get(1).equals(p))
                out.add(df.getOWLLiteral(q.get(2), df.getOWLDatatype(IRI.create(q.get(3)))));   // lexical + datatype
        }
        return out;
    }
    @Override public Node<OWLNamedIndividual> getSameIndividuals(OWLNamedIndividual ind) {
        ensureIndividuals(); throwIfInconsistent();
        Node<OWLNamedIndividual> n = sameGroupByIri.get(ind.getIRI().toString());
        return n != null ? n : new OWLNamedIndividualNode(ind);   // contract: the node always contains ind itself
    }
    @Override public NodeSet<OWLNamedIndividual> getDifferentIndividuals(OWLNamedIndividual ind) {
        ensureIndividuals(); throwIfInconsistent();
        Set<Node<OWLNamedIndividual>> nodes = new HashSet<>();
        for (OWLNamedIndividual d : differentOf.getOrDefault(ind.getIRI().toString(), Collections.emptySet())) {
            nodes.add(new OWLNamedIndividualNode(d));
        }
        return new OWLNamedIndividualNodeSet(nodes);
    }
}
